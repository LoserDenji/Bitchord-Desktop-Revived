### The short notices at the bottom of the window.

airplay-failed = something went wrong
# The card's window title. Experimental: it uses an unofficial Shazam service.
recognize-overline = Recognize song · Experimental
# The command: in the tray menu, the shortcuts, the palette, and on the search box.
recognize-song = Recognize song
recognize-experimental = Experimental
recognize-waiting = Waiting for sound…
recognize-waiting-line = Play the song in another app
recognize-listening = Listening…
recognize-listening-line = Hearing it, keep it playing
recognize-identifying = Identifying…
recognize-identifying-line = Asking Shazam
recognize-no-match = No match
recognize-no-match-line = Shazam doesn't know this one
recognize-failed = Couldn't recognize it
recognize-unsupported = This computer can't record what it plays
recognize-no-device = There's no sound output to listen to
recognize-nothing-playing = Nothing is playing
recognize-device-changed = The sound output changed. Try again.
recognize-offline = Couldn't reach Shazam. Check your connection.
recognize-no-answer = Shazam didn't answer. Try again in a moment.
# Buttons on the card.
recognize-playing = Now playing
recognize-play = Play
recognize-playlist = Add to playlist
recognize-cancel = Cancel
recognize-dismiss = Dismiss
toast-lyrics-saved = Lyrics saved
toast-lyrics-save-failed = Couldn't save the lyrics
toast-lyrics-reset-failed = Couldn't reset the lyrics

toasts-local-none = No new songs in those files
toasts-local-added =
    { $count ->
        [one] Added 1 song to Local music
       *[other] Added { $count } songs to Local music
    }
toasts-discord-saved = Discord account saved
toasts-discord-saved-as = Discord account saved as { $name }
toasts-discord-failed = Connecting Discord failed: { $error }
# The phone pairing and hand-off notices.
toasts-connect-paired = Paired with { $name }.
toasts-connect-unreachable = Couldn't reach { $name }.
toasts-connect-no-answer = Didn't hear back from { $name }.
toasts-connect-playing-from = Playing from { $from }.
toasts-connect-playing-here = Playing here, from { $name }.
toasts-connect-controlling = Controlling { $name }.
toasts-connect-sent = Sent playback to { $name }.
toasts-connect-kept = Kept playback on { $name }.
toasts-connect-kept-on = Couldn't play on this computer. Kept playback on { $name }.
toasts-connect-they-keep = Couldn't play on this computer. { $name } keeps the source.
toasts-connect-cant-play-this = This track can't play on { $name }.
toasts-connect-cant-play-that = That track can't play on { $name }.
toasts-connect-cant-play-computer = That track can't play on this computer.
toasts-connect-no-takeback-jam = Cannot take playback while in a Jam.
toasts-connect-addon-phone-only = { $name } only runs on the phone.
toasts-connect-addon-url-rejected = Rejected invalid addon URL for { $name }.
toasts-connect-addon-exists = { $name } is already added.
toasts-connect-addon-added = Added addon { $name }.
toasts-connect-save-failed = Could not save Connect setting: { $error }
toasts-connect-saved-retry = Saved for BitChord Connect; Mochy Link will retry on next save.
toasts-connect-name-failed = Failed to save computer name: { $error }
toasts-connect-icon-failed = Could not save icon style: { $error }
toasts-connect-forgot = Forgot { $name }.
toasts-connect-forget-failed = Could not forget { $name }: { $error }
toasts-connect-renamed = Updated device name.
toasts-connect-saved-link-failed = Saved for Mochy Link; Connect to Phone failed: { $error }
toasts-connect-saved-phone-retry = Saved for Connect to Phone; Mochy Link will retry on Save.
toasts-connect-pc-name-failed = Failed to save PC name: { $error }
toasts-connect-syncing = Syncing library with { $name }...
toasts-connect-unlinked = Unlinked { $name }.
