### Settings: the page's categories, sections, rows and their descriptions.
###
### Each line is a message: its id, then `=`, then the text. Translate the text only.
### Keep { $name }-style variables as they are; they can go anywhere in the sentence.
### The descriptions under a setting say what it does in a sentence or two; buttons and
### row titles have less room, so keep those short.

## The page and its categories

settings-playback = Redare
settings-lyrics = Versuri
settings-appearance = Aspect
settings-connections = Conexiuni
settings-account = Cont
settings-general = General
settings-keyboard-shortcuts = Comenzi rapide de la tastatură
settings-about = Despre
settings-advanced = Avansat
# The headings the categories are grouped under, down the side.
settings-group-listening = Ascultare
settings-group-look = Aspect
settings-group-accounts = Conturi
settings-group-app = Aplicație
# Above the settings a search finds, where a category's name goes otherwise.
settings-search-results = Rezultatele căutării
settings-title = Setări
settings-search-box = Caută în setări
# A button above the settings, there while one changed here waits for the next start.
settings-restart-to-apply = Repornește pentru a aplica modificările

## Account

settings-sign-out = Deconectează-te
settings-channel = Canal
settings-not-signed-in = Nu ești conectat
settings-not-signed-in-desc = Conectează-te pentru a vedea recomandările, biblioteca și aprecierile tale.
settings-sign-in-with-google = Conectează-te prin Google
settings-sign-in-finish = Finalizează conectarea în fereastra care s-a deschis.
settings-sign-in-with-cookies = Conectează-te cu ajutorul cookie-urilor
settings-sign-in-with-cookies-desc = Lipește antetul Cookie din browser de pe youtube.com sau music.youtube.com.
settings-paste-cookies = Lipește cookie-urile
settings-open-in-browser = Deschide în browser
settings-cookie-instructions = Conectează-te la youtube.com sau music.youtube.com într-o fereastră privată a browserului și deschide instrumentele pentru dezvoltatori (F12 sau ⌥⌘I pe Mac). În fila Network, reîncarcă pagina, dă clic pe o solicitare și copiază antetul Cookie. Apoi închide fereastra privată fără să te deconectezi, ca browserul să nu mai folosească acea sesiune.
settings-cookie-hint = Antet Cookie (SAPISID=…; SID=…)
settings-sign-in = Conectează-te
settings-another-channel = Alt canal
settings-channel-not-during-transfer = Indisponibil în timpul transferului
settings-switching = Se schimbă canalul…
settings-music-premium = Contul meu are YouTube Music Premium

## Playback

settings-autoplay = Redare automată
settings-autoplay-desc = Continuă cu piese similare când se termină lista de redare.
settings-resume-on-open = Reia redarea la deschiderea aplicației
settings-resume-on-open-desc = Continuă ultima piesă de unde ai rămas, inclusiv când aplicația pornește în zona de notificare la conectarea în sistem.
settings-gapless-playback = Redare fără pauze
settings-crossfade-bass-swap = Schimb de bas
settings-skip-silence = Omite liniștea de la final
settings-double-click-play = Dublu clic pentru a reda o piesă
settings-double-click-play-desc = Un singur clic selectează piesa din listă. Dă dublu clic ca să o redai.
settings-hide-explicit-songs = Ascunde piesele cu conținut explicit
settings-playlist-suggestions = Piese sugerate în playlisturi
settings-show-podcasts = Arată podcasturile
settings-show-comments = Arată comentariile
settings-use-youtubes-restricted-mode = Folosește Modul restricționat YouTube

## Song ratings

settings-song-ratings = Evaluarea pieselor
settings-ratings-unlike-notices = Notificări la retragerea aprecierilor
settings-ratings-unlike-notices-desc = Arată butonul „Anulează acțiunea” înainte de a trimite modificarea la YouTube Music.
settings-ratings-safe-likes = Protejează piesele apreciate
settings-ratings-hold-to-remove = Ține apăsat pentru a retrage aprecierea

## Sound

settings-volume-normalization = Normalizarea volumului
settings-logarithmic-volume = Volum logaritmic
settings-volume-step = Pas de volum
settings-volume-step-desc = Cât se modifică volumul la fiecare pas al rotiței mouse-ului sau la apăsarea comenzilor de volum.
settings-output-device = Redă pe
settings-pinned-devices = Dispozitive fixate
settings-pinned-devices-desc = Fixează două plăci de sunet ca să poți comuta redarea între ele de la tastatură. Alege combinația de taste în Setări > Comenzi rapide de la tastatură.
settings-pin-a = Dispozitivul A
settings-pin-b = Dispozitivul B
settings-pin-none = Niciun dispozitiv fixat
settings-this-computer = Acest computer
settings-on-your-network = În rețeaua ta
settings-playing-on = Se redă pe { $name }
settings-windows-default = Implicit în Windows
settings-system-default = Implicit în sistem
settings-normalization-off-desc = Piesele se redau la volumul original. Modul Normal le aduce pe toate la același nivel, modul Tare la un nivel comun mai ridicat, iar modul Încet la un nivel comun mai scăzut.
settings-normalization-loud-desc = Piesele se redau la același nivel, mai ridicat, cu 3 dB peste Normal: volumul pieselor puternice scade mai puțin, iar al celor mai slabe crește cu până la 6 dB.
settings-normalization-normal-desc = Piesele se redau la același nivel. Volumul pieselor puternice scade ca pe YouTube Music, iar al celor mai slabe crește cu până la 6 dB.
settings-normalization-quiet-desc = Piesele se redau la același nivel mai scăzut. Volumul pieselor puternice scade mai mult, astfel încât rareori trebuie mărit cel al pieselor mai slabe.

## Equalizer

settings-equalizer = Egalizator
settings-preset = Presetare
settings-custom = Personalizat
settings-equalizer-preset = Presetare egalizator
settings-prevent-clipping = Previne distorsiunile

## Speed and effects

settings-speed = Viteză
settings-keep-pitch = Păstrează tonalitatea
settings-reverb = Reverberație
settings-reverb-desc = Piesele sună ca într-o cameră sau într-o sală. Doar tu auzi efectul. Descărcările rămân neschimbate.
settings-reverb-room-size = Dimensiunea încăperii
settings-reverb-room = Cameră
settings-reverb-hall = Sală
settings-reverb-big-hall = Sală mare
settings-playback-speed-jam-note = În timpul unei sesiuni se revine la redarea normală, ca toată lumea să audă aceeași piesă.
settings-remembered-songs = Piese memorate
settings-remembered-eq = Egalizator: { $preset }
settings-remembered-forget = Uită
settings-remembered-forget-all = Uită tot
settings-remembered-count =
    { RO_PLURAL($count) ->
        [one] { $count } piesă
        [few] { $count } piese
       *[other] { $count } de piese
    }

## Music videos

settings-songs-not-videos = Redă piesele în locul videoclipurilor
settings-show-music-videos = Arată videoclipurile muzicale
settings-video-quality = Calitate video
settings-ambient-light = Lumină ambientală
settings-animated-covers = Coperte animate
settings-hide-videos-in-search = Ascunde videoclipurile din căutări
settings-hide-videos-in-search-desc = Arată doar piese, albume, artiști și playlisturi în rezultatele căutării.
settings-home-music-videos = Arată videoclipuri muzicale pe pagina principală
settings-home-music-videos-desc = Include videoclipurile și secțiunile cu videoclipuri muzicale pe pagina principală.
settings-widescreen-home-videos = Miniaturi panoramice pe pagina principală
settings-widescreen-home-videos-desc = Pe pagina principală, miniaturile videoclipurilor muzicale apar în format 16:9 în loc de format pătrat.
settings-skip-non-music-parts = Omite secvențele fără muzică

## Lyrics

settings-romanization = Transliterare în alfabetul latin
settings-skip-romanization = Nu translitera aceste limbi
settings-skip-romanization-desc = Păstrează scrierea originală când sursa versurilor indică una dintre aceste limbi. Traducerea rămâne disponibilă.
settings-roman-only = Doar versuri transliterate
settings-translation = Traducere
settings-translate-into = Tradu în
settings-translate-fallback = Limbă de traducere de rezervă
settings-translate-fallback-desc = Folosită când versurile piesei sunt deja în limba principală de traducere.
settings-translate-fallback-none = Niciuna
settings-skip-translation = Nu traduce din aceste limbi
settings-skip-translation-desc = Păstrează versurile originale când sursa indică una dintre aceste limbi. Transliterarea rămâne disponibilă.
settings-text-size = Dimensiunea textului
settings-text-size-desc = Mărește sau micșorează versurile în raport cu dimensiunea stabilită de temă.
settings-larger = Mai mare
settings-smaller = Mai mic
settings-theme-default = Ca în temă
settings-lyrics-font = Fontul versurilor
settings-lyrics-font-desc = Se aplică doar versurilor. Transliterarea și traducerea păstrează fontul aplicației.
settings-lyrics-font-app = Fontul aplicației
settings-lyrics-full-frame-rate = Versuri la rata de reîmprospătare a ecranului

## Lyrics timing

settings-timing-offset = Decalaj
settings-timing-offset-desc = Afișează toate versurile mai târziu (+) sau mai devreme (−).
settings-word-synced-trim = Ajustare pentru sincronizarea pe cuvinte
settings-word-synced-trim-desc = Decalaj suplimentar pentru versurile sincronizate pe silabe sau cuvinte.
settings-line-synced-trim = Ajustare pentru sincronizarea pe versuri
settings-line-synced-trim-desc = Decalaj suplimentar pentru versurile sincronizate rând cu rând.
settings-later = Mai târziu
settings-earlier = Mai devreme

## Lyrics sources

settings-lyrics-sources = Surse de versuri
settings-lower = Mai jos
settings-higher = Mai sus

## Appearance

settings-mode = Mod
settings-artist-column = Coloană pentru artiști în listele de piese
settings-artist-column-desc = În listele de piese suficient de late, artiștii apar într-o coloană separată în loc să apară sub titlu.
settings-hide-covers = Ascunde coperțile
settings-hide-covers-desc = Lasă fiecare copertă ca o dală neutră și nu descarcă imagini, astfel încât fundalul și culorile de accent să vină din temă, nu din piesă.
settings-animated-background = Fundal animat
settings-high-refresh = Rată de reîmprospătare ridicată
settings-high-refresh-desc = Redarea și animațiile urmează rata de reîmprospătare a ecranului, de exemplu 120 de cadre pe secundă. Consumul de energie crește cât timp fereastra este vizibilă.
settings-always-show-scrollbars = Afișează mereu barele de derulare
settings-rubber-band-scrolling = Derulare elastică
settings-rubber-band-scrolling-desc = Pagina trece puțin de marginea de sus sau de jos și revine. Dacă dezactivezi opțiunea, se oprește la margine.
settings-pulse-with-the-music = Pulsează în ritmul muzicii
settings-font = Font
settings-zoom = Zoom
settings-themes-font = Fontul temei
settings-looking-for-fonts = Se caută fonturi…

## Mini player

settings-mini-player = Miniplayer
settings-auto-mini-player = Activează miniplayerul când fereastra devine inactivă
settings-auto-mini-player-desc = Când treci la altă aplicație, fereastra devine miniplayer. Când revii la ytm-rs, se restabilește fereastra completă. Un clic pe miniplayer îl păstrează deschis.
settings-pill-mini-player = Miniplayer în formă de capsulă
settings-mini-autohide = Ascunde automat comenzile
settings-mini-swipe = Glisare în colț
settings-mini-swipe-desc = Glisează cu două degete pe touchpad deasupra miniplayerului pentru a-l muta într-un colț al ecranului în loc să modifici volumul.
settings-mini-next-line = Afișează versul următor
settings-mini-next-line-desc = Dacă încap ambele versuri, următorul apare sub cel curent într-o nuanță mai estompată.
settings-mini-translation = Afișează traducerea versurilor
settings-mini-translation-desc = Dacă ai activat traducerea în secțiunea Versuri, aceasta apare sub fiecare vers pe card sau în locul lui în capsulă.
settings-mini-pill-extended = Păstrează capsula extinsă în modul versuri
settings-mini-cover-bg = Copertă ca fundal
settings-mini-cover-blur = Gradul de estompare a copertei
settings-mini-cover-opacity = Opacitatea copertei
settings-mini-pill-opacity = Opacitatea capsulei
settings-mini-pill-opacity-desc = Cât de opac este fundalul capsulei și al cardului fără copertă. Textul, coperta și butoanele rămân opace.
settings-keep-on-top = Mereu deasupra
settings-keep-on-top-desc = Miniplayerul rămâne deasupra celorlalte ferestre.
settings-mini-all-spaces = Arată pe toate desktopurile
settings-mini-all-spaces-desc = Dezactivează opțiunea pentru a păstra miniplayerul fixat pe un singur desktop.
settings-pill-mini-player-restart-desc = Stilul miniplayerului se schimbă la următoarea pornire.
settings-keep-on-top-wayland = Mereu deasupra pe Wayland
settings-keep-on-top-wayland-restart-desc = Fereastra se schimbă la următoarea pornire.

## App icon

settings-preview = Previzualizare

## Connections

settings-lastfm-desc = Înregistrează piesele ascultate pe profilul tău Last.fm.
settings-disconnect = Deconectează
settings-connect = Conectează

## Language

# { $language } is the system's language, in its own name.
settings-language-system = Sistem ({ $language })
settings-language = Limbă
settings-language-desc = Limba interfeței. Titlurile pieselor, numele și secțiunile YouTube Music folosesc limba aleasă mai jos pentru informațiile despre piese.
settings-language-restart-desc = Limba aplicației se schimbă la următoarea pornire.

## Song info: the language and country YouTube Music answers in. Separate from Language above.


## Sharing: what Copy link and Share hand out.

settings-hidden-home = Secțiuni ascunse pe pagina principală
settings-hidden-home-none = Nu ai ascuns nimic. Pentru a ascunde o secțiune de pe pagina principală, folosește meniul ⋮ de lângă titlu.
settings-hidden-home-show = Arată

## Window

settings-window = Fereastră
settings-home = Acasă
settings-close-to-tray = Închide în zona de notificare
settings-tray-no-host = Acest desktop nu are o zonă de notificare pentru pictogramă. Pe GNOME, extensia AppIndicator adaugă una.
settings-song-notifications = Notificări despre piese
settings-media-controls = Comenzi multimedia
settings-media-controls-desc = Arată piesa în comenzile multimedia ale sistemului, de exemplu în panoul afișat de Windows la apăsarea tastelor multimedia și de volum. Dacă dezactivezi opțiunea, tastele multimedia nu mai controlează aplicația.
settings-title-bar = Bară de titlu
settings-title-bar-restart-desc = Bara de titlu se schimbă la următoarea pornire.
settings-collapse-sidebar = Restrânge bara laterală
settings-renderer-restart-desc = Aplicația folosește noul motor grafic de la următoarea pornire.
settings-settings-file = Fișier de setări
settings-settings-file-desc = Salvează preferințele într-un fișier sau importă-le dintr-un fișier, de exemplu pe alt computer. Fișierul nu include datele de conectare, contul, setările ferestrei, dispozitivul audio sau dosarul de descărcări al acestui computer. Importul repornește aplicația.
settings-export-settings = Exportă…
settings-import-settings = Importă…
settings-export-settings-title = Exportă setările
settings-import-settings-title = Importă setările

## Downloads

settings-downloads = Descărcări
settings-download-folder = Dosar de descărcări
settings-file-format-mp3 = MP3 (convertit)
settings-change = Schimbă
settings-open = Deschide
settings-file-format = Formatul fișierului
settings-file-format-aac = AAC (.m4a)

## Network

settings-network = Rețea
settings-local-network = Caută boxe în rețea
settings-local-network-hint = Este posibil ca firewallul să îți ceară să permiți accesul aplicației
settings-airplay-searching = Se caută boxe…
settings-speakers-none = Nu s-au găsit boxe
settings-backup-stream-prompt-settings = Setări
settings-backup-stream-prompt-dismiss = Nu acum
settings-proxy = Proxy
settings-proxy-use-system = Folosește setările Windows
settings-proxy-use-system-system = Folosește setările sistemului
settings-proxy-off = Fără proxy
settings-system-proxy = Proxy de sistem
settings-saved = Salvat
settings-save = Salvează
settings-checking = Se verifică…
settings-proxy-test-desc = Verifică dacă YouTube Music răspunde cu setarea aleasă.
settings-test-connection = Testează conexiunea
settings-test = Testează
settings-proxy-no-host = adresa trebuie să includă o gazdă
settings-proxy-no-port = adresa trebuie să includă un port, de exemplu :8080
settings-proxy-timed-out = serverul proxy nu a răspuns la timp.
settings-proxy-sign-in-refused = serverul proxy nu a acceptat numele de utilizator sau parola.
settings-proxy-not-found = nu s-a putut găsi adresa serverului proxy.
settings-proxy-restart-desc = Noua setare proxy se aplică la următoarea pornire.

## Storage

settings-storage = Stocare
settings-clear-cache = Golește memoria cache
settings-history = Păstrează istoricul de ascultare
settings-history-data = Istoric de ascultare
settings-clear-history = Golește istoricul
settings-export-history = Exportă istoricul
settings-history-cleared = Istoricul de ascultare a fost golit
settings-history-exported = { RO_PLURAL($count) ->
    [one] S-a exportat { $count } redare
    [few] S-au exportat { $count } redări
   *[other] S-au exportat { $count } de redări
    }

## Keyboard shortcuts

settings-space = Spațiu
settings-ctrl = Ctrl
settings-shortcut-open-settings = Deschide setările
settings-search = Caută
settings-shift = Shift
settings-shortcut-device = Comută între cele două dispozitive de ieșire fixate
settings-shortcut-jump = Salt la 0%, 10% … 90% din durata piesei
settings-lyrics-and-now-playing = Versuri și ecranul de redare

## Updates

settings-updates = Actualizări
settings-checking-for-updates = Se caută actualizări…
settings-update-channel = Canal de actualizare
settings-nightly = Nightly
settings-stable = Stabil
settings-restart-to-update = Repornește pentru actualizare
settings-download = Descarcă
settings-check-now = Verifică acum

## About

settings-copy = Copiază
