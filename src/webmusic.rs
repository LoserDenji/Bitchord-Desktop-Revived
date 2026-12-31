//! Signed-in `/player` call as the YouTube Music web client, for songs the anonymous
//! visionOS client refuses: Music Premium only and age-restricted.
//!
//! Its stream URLs carry challenges that [`crate::jsc`] solves. Premium accounts need
//! no PO token for them, so this path is used only when the account has Premium;
//! otherwise googlevideo cuts the stream off after about 1 MiB.
//! Mirrors yt-dlp's `web_music` client; update together if YouTube changes it.

use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::Url;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use crate::innertube::Stream;
use crate::jsc::{Player, Script, Solver};

pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
const VERSION: &str = "1.20260707.12.00";

/// The signed-in Google session: the youtube.com cookies the sign-in window captured,
/// plus which signed-in account and channel they are for.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Session {
    pub cookie: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    listening_key: Option<[u8; 20]>,
    session_index: u32,
    /// Brand channel to act as (X-Goog-PageId), when it isn't the account's own.
    #[serde(default)]
    page_id: Option<String>,
    /// The signed-in browser's visitor ID: signed-in requests carry it, as the site's do,
    /// not an anonymous visitor's.
    #[serde(default)]
    pub visitor_data: Option<String>,
    /// The Google account's own ID (from `datasyncId`), the same across sign-ins: what
    /// the local listening history tells accounts apart by. Sessions saved before it
    /// was kept get it on their next check.
    #[serde(default)]
    pub user: Option<String>,
    /// Cookies Google replaced while answering a request made from here (the Premium
    /// check, the web player), for the API to take into the session.
    #[serde(skip)]
    replaced: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// Which sign-in this is: every copy of it (newer cookies, another channel) has
    /// the same, another sign-in never does. Saved with the session, so a synced
    /// playlist keeps matching its sign-in across a restart instead of meeting a
    /// process-local counter reborn at 1 — the id is random, not counted, so a
    /// previous run's sign-ins never share one with this run's.
    #[serde(default = "new_login")]
    login: u64,
}

fn new_login() -> u64 {
    uuid::Uuid::new_v4().as_u128() as u64
}

/// Google has signed the session out (password change, "sign out everywhere", or a
/// copy it took for stolen).
#[derive(Debug)]
pub struct Revoked;

impl std::fmt::Display for Revoked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Google signed this session out")
    }
}

impl std::error::Error for Revoked {}

/// The credential the session is saved under (see [`crate::vault`]).
const VAULT: &str = "google session";
/// Where versions up to 0.2.12 kept the session, in plain text; moved into the
/// credential store on first launch.
const FILE: &str = "account.json";
/// Where versions up to 0.2.11 kept the session (rustypipe's cache).
const LEGACY: &str = "rustypipe_cache.json";

impl Session {
    pub fn new(cookie: String, session_index: u32, page_id: Option<String>) -> Self {
        let mut session = Self { cookie, listening_key: None, session_index, page_id, visitor_data: None, user: None, replaced: Default::default(), login: new_login() };
        session.listening_key = session.listening_digest();
        session
    }

    /// The brand channel this session acts as; `None` for the Google account's own.
    pub fn channel(&self) -> Option<&str> {
        self.page_id.as_deref()
    }

    /// Which sign-in this is (see [`new_login`]); a synced playlist keeps the one it was
    /// made with, and another sign-in never matches it.
    pub fn login_id(&self) -> u64 {
        self.login
    }

    /// The same sign-in acting as another of its channels (`None`: the account's own).
    pub fn on_channel(&self, page_id: Option<String>) -> Self {
        Self { page_id, ..self.clone() }
    }

    /// The brand channel being acted as (`X-Goog-PageId`), when it isn't the account's own.
    pub fn page_id(&self) -> Option<&str> {
        self.page_id.as_deref()
    }

    /// `None` when signed out. A session saved by an older version is carried over.
    pub fn load(data_dir: &Path) -> Option<Self> {
        if let Some(s) = crate::vault::get(VAULT, data_dir).and_then(|b| serde_json::from_slice(&b).ok()) {
            // No plain copy may outlive the move (an interrupted one, or an older version run since).
            Self::forget_plain(data_dir);
            return Some(s);
        }
        if let Some(s) = std::fs::read(data_dir.join(FILE)).ok().and_then(|b| serde_json::from_slice::<Self>(&b).ok()) {
            // Only delete the plain copies once the credential store has it.
            if s.save(data_dir) {
                Self::forget_plain(data_dir);
                log::info!("signed-in session moved into the credential store");
            }
            return Some(s);
        }
        let cache: Value = serde_json::from_str(&std::fs::read_to_string(data_dir.join(LEGACY)).ok()?).ok()?;
        let auth = &cache["auth_cookie"];
        let index = auth["session_index"].as_u64().or_else(|| auth["session_index"].as_str()?.parse().ok()).unwrap_or(0);
        let s = Self::new(auth["cookie"].as_str()?.to_owned(), index as u32, auth["channel_syncid"].as_str().map(str::to_owned));
        log::info!("signed-in session carried over from the previous version");
        if s.save(data_dir) {
            Self::forget_plain(data_dir);
        }
        Some(s)
    }

    /// Save to the credential store; false when it refused.
    pub fn save(&self, data_dir: &Path) -> bool {
        match crate::vault::set(VAULT, data_dir, &serde_json::to_vec(self).unwrap_or_default()) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("couldn't save the session: {e:#}");
                false
            }
        }
    }

    /// Sign out: forget the session, including an older version's copy of it.
    pub fn remove(data_dir: &Path) {
        crate::vault::delete(VAULT, data_dir);
        Self::forget_plain(data_dir);
    }

    /// Remove the plain-text copies older versions kept.
    fn forget_plain(data_dir: &Path) {
        let _ = std::fs::remove_file(data_dir.join(FILE));
        let legacy = data_dir.join(LEGACY);
        if let Some(mut cache) = std::fs::read(&legacy).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            && let Some(obj) = cache.as_object_mut().filter(|o| o.contains_key("auth_cookie"))
        {
            obj.remove("auth_cookie");
            let _ = std::fs::write(&legacy, serde_json::to_vec(&cache).unwrap_or_default());
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.cookie.split(';').find_map(|kv| kv.trim().strip_prefix(name)?.strip_prefix('='))
    }

    /// Whether the cookie header carries a first-party SAPISID cookie needed by music.youtube.com.
    pub fn has_auth_cookie(&self) -> bool {
        ["SAPISID", "__Secure-1PAPISID"].iter().any(|name| self.get(name).is_some_and(|v| !v.trim().is_empty()))
    }

    /// `SAPISIDHASH` authorization, as the web clients send it.
    fn authorization(&self, origin: &str) -> anyhow::Result<String> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let parts: Vec<String> = [("SAPISIDHASH", "SAPISID"), ("SAPISID1PHASH", "__Secure-1PAPISID"), ("SAPISID3PHASH", "__Secure-3PAPISID")]
            .iter()
            .filter_map(|(scheme, cookie)| {
                let sid = self.get(cookie)?;
                let hash = Sha1::digest(format!("{ts} {sid} {origin}"));
                Some(format!("{scheme} {ts}_{hash:x}"))
            })
            .collect();
        anyhow::ensure!(!parts.is_empty(), "signed-in session has no SAPISID cookie");
        Ok(parts.join(" "))
    }

    /// Add the signed-in headers for a request to `origin`.
    pub fn sign(&self, req: reqwest::RequestBuilder, origin: &str) -> anyhow::Result<reqwest::RequestBuilder> {
        let mut req = req
            .header("Cookie", &self.cookie)
            .header("Authorization", self.authorization(origin)?)
            .header("X-Goog-AuthUser", self.session_index.to_string());
        if let Some(p) = &self.page_id {
            req = req.header("X-Goog-PageId", p);
        }
        Ok(req)
    }

    /// Google keeps a signed-in session alive by replacing its cookies as it's used
    /// (`__Secure-1PSIDTS`, `SIDCC`, …), and treats a copy that never takes the new
    /// ones as stolen. The session with these `Set-Cookie` headers applied, when they
    /// change anything. Only youtube.com-wide cookies count, and deletions are left out:
    /// a revoked session is noticed by the signed-out answers instead.
    pub fn updated<'a>(&self, set_cookies: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        let year = 1970 + crate::unix_secs() / 31_556_952;
        let mut jar: Vec<(String, String)> = self
            .cookie
            .split(';')
            .filter_map(|kv| kv.trim().split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
            .collect();
        let mut changed = false;
        for line in set_cookies {
            let mut parts = line.split(';');
            let Some((name, value)) = parts.next().and_then(|kv| kv.trim().split_once('=')) else { continue };
            let attr = |key: &str| parts.clone().find_map(|a| a.trim().split_once('=').filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim()));
            let wide = attr("domain").is_some_and(|d| d.trim_start_matches('.').eq_ignore_ascii_case("youtube.com"));
            let gone = value.is_empty()
                || attr("max-age").is_some_and(|a| a.parse::<i64>().is_ok_and(|a| a <= 0))
                || attr("expires").and_then(|e| e.split(|c: char| !c.is_ascii_digit()).find(|t| t.len() == 4)?.parse::<u64>().ok()).is_some_and(|y| y < year);
            if !wide || gone {
                continue;
            }
            match jar.iter_mut().find(|(k, _)| k == name) {
                Some((_, v)) if v == value => {}
                Some((_, v)) => {
                    *v = value.to_owned();
                    changed = true;
                }
                None => {
                    jar.push((name.to_owned(), value.to_owned()));
                    changed = true;
                }
            }
        }
        changed.then(|| Self {
            listening_key: self.listening_digest(),
            cookie: jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; "),
            ..self.clone()
        })
    }

    /// Ask Google for fresh session cookies, as an open YouTube tab does every few
    /// minutes: the `Set-Cookie` headers it answers with. Fails with [`Revoked`] when
    /// Google no longer knows the session.
    pub async fn rotate(&self, http: &reqwest::Client) -> anyhow::Result<Vec<String>> {
        const ACCOUNTS: &str = "https://accounts.youtube.com";
        let resp = http
            .post(format!("{ACCOUNTS}/RotateCookies"))
            .header("User-Agent", UA)
            .header("Origin", ACCOUNTS)
            .header("Content-Type", "application/json")
            .header("Cookie", &self.cookie)
            .body(r#"[000,"-0000000000000000000"]"#)
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            anyhow::bail!(Revoked);
        }
        Ok(resp.error_for_status()?.headers().get_all("set-cookie").iter().filter_map(|c| c.to_str().ok().map(str::to_owned)).collect())
    }

    /// The `Set-Cookie` lines collected since the last call.
    pub fn take_replaced(&self) -> Vec<String> {
        std::mem::take(&mut *self.replaced.lock().unwrap())
    }

    /// Note a response's `Set-Cookie` lines for the API to take in.
    pub fn note_replaced(&self, headers: &reqwest::header::HeaderMap) {
        let lines: Vec<String> = headers.get_all("set-cookie").iter().filter_map(|c| c.to_str().ok().map(str::to_owned)).collect();
        if !lines.is_empty() {
            self.replaced.lock().unwrap().extend(lines);
        }
    }

    /// The same Google sign-in as `other`, whatever the cookies' age and whichever of
    /// its channels either acts as: the cookies are the sign-in's.
    pub fn same_login(&self, other: &Self) -> bool {
        self.login == other.login
    }

    // Older sessions have no pinned digest. Capture theirs before replacing cookies.
    fn listening_digest(&self) -> Option<[u8; 20]> {
        self.listening_key.or_else(|| {
            let sid = ["SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID"].into_iter().find_map(|c| self.get(c))?;
            Some(Sha1::digest(sid).into())
        })
    }

    pub fn scope_key(&self) -> Option<String> {
        Some(self.listening_digest()?.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// Which account and channel the local listening history files plays under: a short
    /// hash, never the IDs themselves. `None` until the account's ID is known.
    pub fn history_key(&self) -> Option<String> {
        use sha2::Digest;
        let user = self.user.as_deref()?;
        let hash = sha2::Sha256::digest(format!("{user}|{}", self.page_id.as_deref().unwrap_or("")));
        Some(hash[..8].iter().map(|b| format!("{b:02x}")).collect())
    }

    async fn post(&self, http: &reqwest::Client, origin: &str, endpoint: &str, client: (&str, &str, &str), body: Value) -> anyhow::Result<Value> {
        let (number, version, ua) = client;
        let req = http
            .post(format!("{origin}/youtubei/v1/{endpoint}?prettyPrint=false"))
            .header("User-Agent", ua)
            .header("X-YouTube-Client-Name", number)
            .header("X-YouTube-Client-Version", version)
            .header("Origin", origin)
            .header("X-Origin", origin);
        let resp = self
            .sign(req, origin)?
            // The Premium check's browse page is about 1 MB, slow through Tor.
            .timeout(std::time::Duration::from_secs(if crate::proxy::active().resolve().is_some() { 30 } else { 10 }))
            .json(&body)
            .send()
            .await?;
        self.note_replaced(resp.headers());
        Ok(resp.error_for_status()?.json().await?)
    }

    /// Upload an audio file to the account's library, like "Upload music" on
    /// music.youtube.com.
    pub async fn upload(&self, http: &reqwest::Client, path: &Path) -> anyhow::Result<()> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let p = path.to_owned();
        let bytes = tokio::task::spawn_blocking(move || std::fs::read(p)).await??;
        anyhow::ensure!(bytes.len() <= 300 * 1024 * 1024, "{name} is larger than 300 MB");
        let start = format!("https://upload.youtube.com/upload/usermusic/http?authuser={}", self.session_index);
        self.resumable(http, &start, "https://music.youtube.com/", format!("filename={name}"), bytes, 600).await?;
        Ok(())
    }

    /// Upload a picture as a playlist's cover, as the pencil on its artwork does on
    /// music.youtube.com: the id of the uploaded image, for `ytm::set_playlist_cover`.
    pub async fn upload_playlist_cover(&self, http: &reqwest::Client, playlist_id: &str, jpeg: Vec<u8>) -> anyhow::Result<String> {
        let referer = format!("https://music.youtube.com/playlist?list={playlist_id}");
        let done = self.resumable(http, "https://music.youtube.com/playlist_image_upload/playlist_custom_thumbnail", &referer, String::new(), jpeg, 60).await?;
        let answer: Value = done.json().await?;
        answer["encryptedBlobId"].as_str().map(str::to_owned).ok_or_else(|| anyhow::anyhow!("YouTube Music didn't take the picture"))
    }

    /// A resumable upload, started at `start` and then sent in one go, with the web
    /// client's headers and the visitor ID on both requests: without them the picture
    /// goes up unbound from the session, and setting it as the cover is refused with
    /// HTTP 403. The finishing response.
    async fn resumable(&self, http: &reqwest::Client, start: &str, referer: &str, start_body: String, bytes: Vec<u8>, send_secs: u64) -> anyhow::Result<reqwest::Response> {
        const ORIGIN: &str = "https://music.youtube.com";
        let req = |url: &str| -> anyhow::Result<reqwest::RequestBuilder> {
            let mut req = http
                .post(url)
                .header("User-Agent", UA)
                .header("Origin", ORIGIN)
                .header("X-Origin", ORIGIN)
                .header("Referer", referer)
                .header("X-YouTube-Client-Name", "67")
                .header("X-YouTube-Client-Version", VERSION)
                .header("Content-Type", "application/x-www-form-urlencoded;charset=utf-8")
                .header("X-Goog-Upload-Protocol", "resumable")
                .header("X-Goog-Upload-Header-Content-Length", bytes.len().to_string());
            if let Some(v) = &self.visitor_data {
                req = req.header("X-Goog-Visitor-Id", v);
            }
            self.sign(req, ORIGIN)
        };
        // Said outright: an empty body goes without a length, which Google refuses (411).
        let start = req(start)?
            .header("X-Goog-Upload-Command", "start")
            .header(reqwest::header::CONTENT_LENGTH, start_body.len())
            .body(start_body)
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?;
        let url = start
            .headers()
            .get("X-Goog-Upload-URL")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| anyhow::anyhow!("YouTube Music didn't accept the upload"))?
            .to_owned();
        let send = req(&url)?
            .header("X-Goog-Upload-Command", "upload, finalize")
            .header("X-Goog-Upload-Offset", "0")
            .body(bytes);
        Ok(send.timeout(std::time::Duration::from_secs(send_secs)).send().await?.error_for_status()?)
    }

    /// Whether the account has Premium, and which check said so: YouTube's top bar logo
    /// (YouTube Premium), or YouTube Music's account menu (YouTube Music Premium, which
    /// the logo doesn't show). Either one saying so is enough. Both checks must settle
    /// negatively for `None`: a failed check stays retryable rather than caching a no.
    pub async fn premium(&self, http: &reqwest::Client) -> anyhow::Result<Option<PremiumFrom>> {
        // Return as soon as either check says Premium; keep waiting after a negative or
        // failed check so the other can still establish it.
        let is_premium = self.is_premium(http);
        let has_music = self.has_music_premium(http);
        tokio::pin!(is_premium, has_music);
        let mut youtube = None;
        let mut music = None;
        while youtube.is_none() || music.is_none() {
            tokio::select! {
                r = &mut is_premium, if youtube.is_none() => { youtube = Some(r); }
                r = &mut has_music, if music.is_none() => { music = Some(r); }
            }
            if matches!(youtube, Some(Ok(true))) {
                return Ok(Some(PremiumFrom::YouTube));
            }
            if matches!(music, Some(Ok(true))) {
                return Ok(Some(PremiumFrom::Music));
            }
        }
        match (youtube.unwrap(), music.unwrap()) {
            (Ok(true), _) => Ok(Some(PremiumFrom::YouTube)),
            (_, Ok(true)) => Ok(Some(PremiumFrom::Music)),
            (Ok(false), Ok(false)) => Ok(None),
            (Ok(false), Err(music)) => {
                log::warn!("YouTube Music Premium check failed: {music:#}");
                Err(music)
            }
            (Err(e), Ok(false)) => Err(e),
            (Err(youtube), Err(music)) => {
                log::warn!("YouTube Music Premium check failed too: {music:#}");
                Err(youtube)
            }
        }
    }

    /// YouTube Music's account menu (`account/account_menu`), signed in as this session.
    pub async fn account_menu(&self, http: &reqwest::Client) -> anyhow::Result<Value> {
        let body = json!({"context": {"client": {"clientName": "WEB_REMIX", "clientVersion": VERSION, "hl": "en", "gl": "US"}}});
        self.post(http, "https://music.youtube.com", "account/account_menu", ("67", VERSION, UA), body).await
    }

    /// Whether the account has YouTube Music Premium, from its account menu on
    /// music.youtube.com (`music_premium_in_menu`).
    async fn has_music_premium(&self, http: &reqwest::Client) -> anyhow::Result<bool> {
        let resp = self.account_menu(http).await?;
        music_premium_in_menu(&resp).ok_or_else(|| anyhow::anyhow!("no account menu"))
    }

    /// Whether the account has YouTube Premium, read from the YouTube top bar logo
    /// the way yt-dlp does.
    async fn is_premium(&self, http: &reqwest::Client) -> anyhow::Result<bool> {
        const WEB: &str = "2.20260708.00.00";
        let body = json!({"context": {"client": {"clientName": "WEB", "clientVersion": WEB, "hl": "en", "gl": "US"}}, "browseId": "FEwhat_to_watch"});
        let resp = self.post(http, "https://www.youtube.com", "browse", ("1", WEB, UA), body).await?;
        let logo = &resp["topbar"]["desktopTopbarRenderer"]["logo"]["topbarLogoRenderer"];
        Ok(logo["iconImage"]["iconType"] == "YOUTUBE_PREMIUM_LOGO"
            || logo["tooltipText"].to_string().to_lowercase().contains("premium"))
    }

    /// The web player's answer for `video_id`, if it's playable. `sts`: the player
    /// script's signature timestamp, see [`player_body`].
    async fn player(&self, http: &reqwest::Client, video_id: &str, sts: u32) -> anyhow::Result<Value> {
        let resp = self.post(http, "https://music.youtube.com", "player", ("67", VERSION, UA), player_body(video_id, sts)).await?;
        check_playability(&resp)?;
        Ok(resp)
    }

    /// The episode's file when `video_id` is from a podcast added by RSS, `None` for
    /// anything YouTube hosts. Needs no Premium, and nothing solved: only the player
    /// script's signature timestamp, which the web player wants even for a feed's file.
    /// The first lookup after a new player version waits while `solver` prepares it
    /// (~5 s, once for each version); that's bounded by the download's read timeout and
    /// the solver's own time limit, and a failure isn't retried for 10 minutes.
    pub async fn feed(&self, http: &reqwest::Client, solver: &Solver, video_id: &str) -> anyhow::Result<Option<Feed>> {
        let player = solver.player(http, Script::Web).await?;
        feed_of(&self.player(http, video_id, player.sts).await?)
    }

    /// `opus`: Premium's Opus (774) first; otherwise AAC, which downloads save as .m4a.
    /// The solver's player is taken cached if one is prepared: `ready` says this path
    /// plays while its version is re-checked, and it must not wait for that check.
    pub async fn audio_stream(&self, http: &reqwest::Client, solver: &Arc<Solver>, video_id: &str, opus: bool) -> anyhow::Result<Audio> {
        let player = solver.player_cached(http, Script::Web).await?;
        let resp = self.player(http, video_id, player.sts).await?;
        if let Some(feed) = feed_of(&resp)? {
            return Ok(Audio::Feed(feed));
        }
        let formats = resp["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
        let f = pick_format(formats, opus).ok_or_else(|| anyhow::anyhow!("no audio stream in web player response"))?;
        log::info!("web music: {video_id} itag {} ({} kbps)", f["itag"], f["bitrate"].as_u64().unwrap_or(0) / 1000);
        Ok(Audio::YouTube(solved(solver, &player, &resp, f).await?))
    }
}

/// The stream of `resp`'s format `f`, the challenges on its URL solved with `player`, the
/// one `resp` was asked for with.
pub async fn solved(solver: &Solver, player: &Player, resp: &Value, f: &Value) -> anyhow::Result<Stream> {
    let size = f["contentLength"].as_str().and_then(|s| s.parse().ok()).ok_or_else(|| anyhow::anyhow!("unknown stream size"))?;
    let duration_ms = f["approxDurationMs"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0);
    let loudness_db = crate::innertube::loudness(resp, f);

    // Either a plain URL, or `signatureCipher` = s=<challenge>&sp=<param>&url=<url>.
    let (raw, cipher) = match f["url"].as_str() {
        Some(u) => (u.to_owned(), None),
        None => {
            let c = f["signatureCipher"].as_str().ok_or_else(|| anyhow::anyhow!("format has no URL"))?;
            let q: Vec<(String, String)> = Url::parse(&format!("http://x/?{c}"))?.query_pairs().into_owned().collect();
            let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
            let url = get("url").ok_or_else(|| anyhow::anyhow!("cipher has no url"))?;
            let s = get("s").ok_or_else(|| anyhow::anyhow!("cipher has no signature"))?;
            (url, Some((s, get("sp").unwrap_or_else(|| "signature".into()))))
        }
    };
    let mut url = Url::parse(&raw)?;
    let mut pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let n = pairs.iter().find(|(k, _)| k == "n").map(|(_, v)| v.clone());
    let (n_out, sig_out) = solver.solve(player, n, cipher.as_ref().map(|(s, _)| s.clone())).await?;
    if let Some(n) = n_out {
        pairs.iter_mut().filter(|(k, _)| k == "n").for_each(|(_, v)| *v = n.clone());
    }
    if let (Some(sig), Some((_, sp))) = (sig_out, cipher) {
        pairs.push((sp, sig));
    }
    url.query_pairs_mut().clear().extend_pairs(pairs);
    Ok(Stream { url: url.into(), size, duration_ms, loudness_db, opus: is_opus(f) })
}

pub enum Audio {
    YouTube(Stream),
    Feed(Feed),
}

/// An episode of a podcast YouTube Music took from an RSS feed: the feed's own file
/// (usually MP3), on the podcast host's server, which the web player plays as it is.
pub struct Feed {
    /// As the feed gives it, often through a chain of tracking redirects.
    pub url: String,
    pub duration_ms: u64,
}

/// Which check found the account's Premium (`Session::premium`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PremiumFrom {
    /// YouTube Premium: YouTube's top bar shows the Premium logo.
    YouTube,
    /// YouTube Music Premium: YouTube Music's account menu says so.
    Music,
}

fn find_all<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    fn walk<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(o) => {
                for (k, v) in o {
                    if k == key {
                        out.push(v);
                    }
                    walk(v, key, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, key, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(v, key, &mut out);
    out
}

/// Whether YouTube Music's account menu (`account/account_menu`) is for a signed-in
/// account: signed-in menus carry `activeAccountHeaderRenderer`, signed-out ones do not.
/// `None` when `menu` isn't an account menu at all.
pub fn menu_signed_in(menu: &Value) -> Option<bool> {
    if find_all(menu, "multiPageMenuRenderer").is_empty() {
        return None;
    }
    Some(!find_all(menu, "activeAccountHeaderRenderer").is_empty())
}

/// Whether YouTube Music's account menu (`account/account_menu`) is a member's: signed
/// in, with no "Get Music Premium" entry (icon `UNLIMITED`, browse id `SPunlimited`,
/// `/music_premium`) and with "Paid memberships" (icon `MONETIZATION_ON`, browse id
/// `SPmemberships`, `/paid_memberships`). Matched by ids and icons, never by the
/// translated titles. Both are asked for: a country without Music Premium offers no
/// upgrade either. `None` when `menu` isn't an account menu at all.
fn music_premium_in_menu(menu: &Value) -> Option<bool> {
    if !menu_signed_in(menu)? {
        return Some(false);
    }
    let links = find_all(menu, "compactLinkRenderer");
    let icon = |icon: &str| links.iter().any(|l| l["icon"]["iconType"] == icon);
    let browse = find_all(menu, "browseEndpoint");
    let page = |id: &str, path: &str| {
        browse.iter().any(|b| b["browseId"] == id || b["canonicalBaseUrl"].as_str().is_some_and(|u| u.starts_with(path)))
            || find_all(menu, "url").iter().any(|u| u.as_str().is_some_and(|u| u.contains(path)))
    };
    let upgrade = icon("UNLIMITED") || page("SPunlimited", "/music_premium");
    let member = icon("MONETIZATION_ON") || page("SPmemberships", "/paid_memberships");
    Some(!upgrade && member)
}

/// The web player's request for `video_id`. Without `sts` (the player script's
/// signature timestamp) it answers "UNPLAYABLE: The page needs to be reloaded", for an
/// episode of a podcast added by RSS too.
fn player_body(video_id: &str, sts: u32) -> Value {
    json!({
        "context": {"client": {"clientName": "WEB_REMIX", "clientVersion": VERSION, "hl": "en", "gl": "US"}},
        "videoId": video_id,
        "playbackContext": {"contentPlaybackContext": {"html5Preference": "HTML5_PREF_WANTS", "signatureTimestamp": sts}},
        "contentCheckOk": true,
        "racyCheckOk": true,
    })
}

fn check_playability(resp: &Value) -> anyhow::Result<()> {
    let playability = &resp["playabilityStatus"];
    let status = playability["status"].as_str().ok_or_else(|| anyhow::anyhow!("web player response has no playability status"))?;
    if status != "OK" {
        return Err(crate::innertube::Refused {
            status: status.to_owned(),
            reason: playability["reason"].as_str().unwrap_or("no reason given").to_owned(),
        }
        .into());
    }
    Ok(())
}

/// The web player's `isExternallyHostedPodcast`: its one progressive format is the
/// feed's file, without challenges to solve (base.js plays its URL unchanged).
fn feed_of(resp: &Value) -> anyhow::Result<Option<Feed>> {
    if resp["videoDetails"]["isExternallyHostedPodcast"] != true {
        return Ok(None);
    }
    let f = &resp["streamingData"]["formats"][0];
    let url = f["url"].as_str().ok_or_else(|| anyhow::anyhow!("RSS episode without a file URL"))?;
    let duration_ms = f["approxDurationMs"]
        .as_str()
        .and_then(|d| d.parse().ok())
        .or_else(|| resp["videoDetails"]["lengthSeconds"].as_str().and_then(|s| s.parse::<u64>().ok()).map(|s| s * 1000))
        .unwrap_or(0);
    Ok(Some(Feed { url: url.to_owned(), duration_ms }))
}

/// The audio format to play, best first. Premium has 774 (Opus, ~256 kbps) and 141
/// (AAC-LC, ~256 kbps); 251 and 140 are the ~128 kbps pair. Opus sounds better at the
/// same bitrate, but 256 kbps of either beats 128 of the other. Without `opus` it's
/// AAC only, which downloads save as a tagged .m4a.
pub fn pick_format(formats: &[Value], opus: bool) -> Option<&Value> {
    let itags: &[u64] = if opus { &[774, 141, 251, 140, 139] } else { &[141, 140, 139] };
    itags.iter().find_map(|itag| formats.iter().find(|f| f["itag"] == *itag))
}

/// Opus in WebM, the format the Opus decoder reads.
fn is_opus(format: &Value) -> bool {
    format["mimeType"].as_str().is_some_and(|m| m.starts_with("audio/webm") && m.contains("opus"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_needs_a_sapisid_with_a_value() {
        let has = |cookie: &str| Session::new(cookie.into(), 0, None).has_auth_cookie();
        assert!(has("SID=x; SAPISID=abc"));
        assert!(has("__Secure-1PAPISID=abc"));
        assert!(!has("SID=x; SAPISID="));
        assert!(!has("SAPISID= ; __Secure-1PAPISID="));
        assert!(!has("__Secure-3PAPISID=abc"));
    }

    /// An account menu as music.youtube.com sends it (trimmed): signed in when `header`,
    /// with the menu's links, each an icon and a browse id.
    fn account_menu(header: bool, links: &[(&str, &str, &str)]) -> Value {
        let items: Vec<Value> = links
            .iter()
            .map(|(icon, id, path)| {
                json!({"compactLinkRenderer": {
                    "icon": {"iconType": icon},
                    "title": {"runs": [{"text": "translated"}]},
                    "navigationEndpoint": {"browseEndpoint": {"browseId": id, "canonicalBaseUrl": path}},
                }})
            })
            .collect();
        let mut menu = json!({
            "sections": [{"multiPageMenuSectionRenderer": {"items": items}}],
            "style": "MULTI_PAGE_MENU_STYLE_TYPE_ACCOUNT",
        });
        if header {
            menu["header"] = json!({"activeAccountHeaderRenderer": {"accountName": {"runs": [{"text": "Someone"}]}}});
        }
        json!({"actions": [{"openPopupAction": {"popup": {"multiPageMenuRenderer": menu}, "popupType": "DROPDOWN"}}]})
    }

    #[test]
    fn music_premium_is_read_from_the_account_menu() {
        const CHANNEL: (&str, &str, &str) = ("ACCOUNT_BOX", "UCabc", "/channel/UCabc");
        const UPGRADE: (&str, &str, &str) = ("UNLIMITED", "SPunlimited", "/music_premium");
        const MEMBERSHIPS: (&str, &str, &str) = ("MONETIZATION_ON", "SPmemberships", "/paid_memberships");
        const SETTINGS: (&str, &str, &str) = ("SETTINGS", "", "");
        // A member: paid memberships, no upgrade.
        assert_eq!(music_premium_in_menu(&account_menu(true, &[CHANNEL, MEMBERSHIPS, SETTINGS])), Some(true));
        // Free: the upgrade, with or without paid memberships (a channel membership).
        assert_eq!(music_premium_in_menu(&account_menu(true, &[CHANNEL, UPGRADE, SETTINGS])), Some(false));
        assert_eq!(music_premium_in_menu(&account_menu(true, &[CHANNEL, UPGRADE, MEMBERSHIPS])), Some(false));
        // Only by its icon, or only by its page, each still counts.
        assert_eq!(music_premium_in_menu(&account_menu(true, &[("UNLIMITED", "", ""), MEMBERSHIPS])), Some(false));
        assert_eq!(music_premium_in_menu(&account_menu(true, &[("", "", "/music_premium"), MEMBERSHIPS])), Some(false));
        assert_eq!(music_premium_in_menu(&account_menu(true, &[("MONETIZATION_ON", "", "")])), Some(true));
        // No upgrade and no memberships (a country without Music Premium): not a member.
        assert_eq!(music_premium_in_menu(&account_menu(true, &[CHANNEL, SETTINGS])), Some(false));
        // Signed out, the menu offers the upgrade and has no header.
        assert_eq!(music_premium_in_menu(&account_menu(false, &[UPGRADE, SETTINGS])), Some(false));
        assert_eq!(music_premium_in_menu(&account_menu(false, &[MEMBERSHIPS])), Some(false));
        // Not an account menu.
        assert_eq!(music_premium_in_menu(&json!({"responseContext": {}})), None);
    }

    #[test]
    fn signed_in_is_read_from_the_account_menu() {
        const SETTINGS: (&str, &str, &str) = ("SETTINGS", "", "");
        assert_eq!(menu_signed_in(&account_menu(true, &[SETTINGS])), Some(true));
        assert_eq!(menu_signed_in(&account_menu(true, &[])), Some(true));
        assert_eq!(menu_signed_in(&account_menu(false, &[SETTINGS])), Some(false));
        assert_eq!(menu_signed_in(&account_menu(false, &[])), Some(false));
        assert_eq!(menu_signed_in(&json!({"responseContext": {}})), None);
        assert_eq!(menu_signed_in(&json!({})), None);
    }

    #[test]
    fn an_rss_episode_is_its_feeds_file() {
        // Shaped as base.js reads it: the 3pp flag, then `formats[0]` played as is.
        let rss = json!({
            "videoDetails": {"videoId": "Bc7er_kdCuE", "lengthSeconds": "3120", "isExternallyHostedPodcast": true},
            "streamingData": {"formats": [{"itag": 18, "mimeType": "audio/mpeg", "url": "https://dts.podtrac.com/redirect.mp3/example.com/ep1.mp3"}]},
        });
        let f = feed_of(&rss).unwrap().unwrap();
        assert_eq!((f.url.as_str(), f.duration_ms), ("https://dts.podtrac.com/redirect.mp3/example.com/ep1.mp3", 3_120_000));
        // Anything YouTube hosts goes on to its own formats.
        let song = json!({"videoDetails": {"videoId": "x", "lengthSeconds": "200"}, "streamingData": {"adaptiveFormats": []}});
        assert!(feed_of(&song).unwrap().is_none());
        let broken = json!({"videoDetails": {"isExternallyHostedPodcast": true}, "streamingData": {"formats": []}});
        assert!(feed_of(&broken).is_err());
    }

    #[test]
    fn only_an_explicit_player_status_can_be_a_refusal() {
        for resp in [json!({}), json!({"playabilityStatus": {"status": null}})] {
            let err = check_playability(&resp).unwrap_err();
            assert!(err.downcast_ref::<crate::innertube::Refused>().is_none());
        }
        assert!(check_playability(&json!({"playabilityStatus": {"status": "OK"}})).is_ok());
        let err = check_playability(&json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "Sign in"}})).unwrap_err();
        let refusal = err.downcast_ref::<crate::innertube::Refused>().unwrap();
        assert_eq!((refusal.status.as_str(), refusal.reason.as_str()), ("LOGIN_REQUIRED", "Sign in"));
    }

    #[test]
    fn the_player_is_asked_with_the_signature_timestamp() {
        // An RSS episode's lookup too: without it, "The page needs to be reloaded".
        let body = player_body("M77cW_SUPm4", 20412);
        assert_eq!(body["videoId"], "M77cW_SUPm4");
        assert_eq!(body["playbackContext"]["contentPlaybackContext"]["signatureTimestamp"], 20412);
        assert_eq!(body["context"]["client"]["clientName"], "WEB_REMIX");
    }

    #[test]
    fn premium_plays_opus_first_and_downloads_stay_aac() {
        let f = |itag: u64, mime: &str| json!({"itag": itag, "mimeType": mime});
        let (aac, opus) = ("audio/mp4; codecs=\"mp4a.40.2\"", "audio/webm; codecs=\"opus\"");
        let all = [f(140, aac), f(141, aac), f(249, opus), f(250, opus), f(251, opus), f(774, opus)];
        let picked = |formats: &[Value], o: bool| pick_format(formats, o).map(|f| (f["itag"].as_u64().unwrap(), is_opus(f)));
        assert_eq!(picked(&all, true), Some((774, true)));
        assert_eq!(picked(&all, false), Some((141, false)));
        // An account without 774 still gets 256 kbps, as AAC.
        assert_eq!(picked(&all[..5], true), Some((141, false)));
        // Without either 256 kbps stream: Opus 251 to play, AAC 140 to download.
        let standard = [f(140, aac), f(251, opus)];
        assert_eq!(picked(&standard, true), Some((251, true)));
        assert_eq!(picked(&standard, false), Some((140, false)));
        // Downloads never take Opus, even when it's all there is.
        assert_eq!(picked(&[f(251, opus)], false), None);
    }

    #[test]
    fn channels_of_one_sign_in_share_its_cookies() {
        let s = Session::new("SID=a; SAPISID=k".into(), 0, None);
        let brand = s.on_channel(Some("42".into()));
        assert!(brand.same_login(&s));
        assert_eq!((brand.channel(), brand.on_channel(None).channel()), (Some("42"), None));
        // Still the same once Google replaces cookies, SAPISID included.
        let dir = tempfile::tempdir().unwrap();
        let event = crate::listening::Event { track: crate::model::Track { id: "song".into(), duration: Some(200), ..Default::default() }, at: 123, played: 90 };
        // the JSON version's store, as a version before the move left it
        let old = crate::listening::OldStore { events: [event.clone()].into(), ..Default::default() };
        std::fs::write(dir.path().join("listening.json"), serde_json::to_vec(&old).unwrap()).unwrap();
        assert_eq!(crate::listening::Listening::load(dir.path(), s.scope_key().as_deref()).events, std::collections::VecDeque::from([event.clone()]));
        let replaced = brand.updated(["SAPISID=new; Domain=.youtube.com"]).unwrap();
        assert!(replaced.same_login(&s));
        let restored: Session = serde_json::from_slice(&serde_json::to_vec(&replaced).unwrap()).unwrap();
        for session in [&replaced, &restored] {
            assert_eq!(session.scope_key(), s.scope_key());
            assert_eq!(crate::listening::Listening::load(dir.path(), session.scope_key().as_deref()).events, std::collections::VecDeque::from([event.clone()]));
        }
        // Another sign-in isn't, even with the same cookies (or none of the ones compared).
        assert!(!Session::new("SID=a; SAPISID=k".into(), 0, None).same_login(&s));
        // One saved and loaded back — what a restart does — is the same sign-in now:
        // its login id rode the save, which is what keeps a synced playlist that was
        // made with it matching it instead of meeting a counter reborn at 1.
        let loaded: Session = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert!(loaded.same_login(&s));
    }

    #[test]
    fn the_scope_key_names_the_account_not_the_credential() {
        let s = Session::new("SID=a; SAPISID=k; __Secure-3PAPISID=three".into(), 0, None);
        // The key follows the SAPISID whatever the rest of the cookie does, so
        // Google's rotations don't re-file a listener's listening.
        let rotated = s.updated(["SID=other; Domain=.youtube.com"]).unwrap();
        assert_eq!(rotated.scope_key(), s.scope_key());
        assert_ne!(s.scope_key(), Session::new("SID=a; SAPISID=other".into(), 0, None).scope_key());
        // One-way: the cookie's value never shows up in the key.
        assert_eq!(s.scope_key().unwrap().find('k'), None);
        assert_eq!(Session::new("SID=a".into(), 0, None).scope_key(), None);
    }

    #[test]
    fn takes_replaced_cookies_but_not_deletions() {
        let s = Session::new("SID=a; __Secure-1PSIDTS=old; SAPISID=k".into(), 0, None);
        let next = s
            .updated([
                "__Secure-1PSIDTS=new; Domain=.youtube.com; Path=/; Expires=Thu, 28-Oct-2027 02:22:00 GMT; Secure; HttpOnly",
                "SIDCC=c; expires=Thu, 28-Oct-2027 02:22:00 GMT; path=/; domain=.youtube.com",
                // Deletions, a host-only cookie and an unchanged one change nothing.
                "SID=gone; Domain=.youtube.com; Expires=Fri, 02-Feb-2024 02:22:00 GMT",
                "SAPISID=; Domain=.youtube.com",
                "SAPISID=x; Domain=.youtube.com; Max-Age=0",
                "YSC=h; Path=/",
                "SID=a; Domain=.youtube.com",
            ])
            .unwrap();
        assert_eq!(next.cookie, "SID=a; __Secure-1PSIDTS=new; SAPISID=k; SIDCC=c");
        assert!(next.updated(["SID=a; Domain=.youtube.com"]).is_none());
        assert!(next.same_login(&s));
    }

    #[test]
    fn carries_over_and_forgets_an_older_versions_session() {
        let dir = std::env::temp_dir().join(format!("bitchord-session-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = json!({
            "clients": {"desktop_music": {"data": {"version": "1.0"}}},
            "auth_cookie": {"cookie": "SAPISID=abc; SID=x", "session_index": "1", "channel_syncid": "brand"}
        });
        std::fs::write(dir.join(LEGACY), legacy.to_string()).unwrap();

        let s = Session::load(&dir).unwrap();
        assert_eq!((s.cookie.as_str(), s.session_index, s.page_id.as_deref()), ("SAPISID=abc; SID=x", 1, Some("brand")));
        // Kept in the credential store only.
        assert!(!dir.join(FILE).exists());
        assert!(crate::vault::get(VAULT, &dir).is_some());
        assert!(s.authorization("https://music.youtube.com").unwrap().starts_with("SAPISIDHASH "));

        // A plain account.json from 0.2.12 moves into the store too.
        std::fs::write(dir.join(FILE), serde_json::to_vec(&s).unwrap()).unwrap();
        crate::vault::delete(VAULT, &dir);
        assert_eq!(Session::load(&dir).unwrap().cookie, s.cookie);
        assert!(!dir.join(FILE).exists());

        Session::remove(&dir);
        assert!(Session::load(&dir).is_none());
        assert!(crate::vault::get(VAULT, &dir).is_none());
        let left: Value = serde_json::from_slice(&std::fs::read(dir.join(LEGACY)).unwrap()).unwrap();
        assert!(left.get("auth_cookie").is_none() && left.get("clients").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
