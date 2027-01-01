### App interface.

status-waiting-transfer = In attesa che finisca il trasferimento dei «Mi piace»…
status-playlist-created = Playlist creata
status-playlist-added = Aggiunto alla playlist
status-added-playlists =
    { $count ->
        [one] Aggiunto alla playlist
       *[other] Aggiunto a { $count } playlist
    }
status-removed-playlists =
    { $count ->
        [one] Rimosso dalla playlist
       *[other] Rimosso da { $count } playlist
    }
status-playlist-updated = Playlist aggiornata
status-playlists-updated = Playlist aggiornate
status-picture-unreadable = Impossibile leggere quell’immagine. Prova con JPEG, PNG o WebP.
status-playlist-sorted = Playlist ordinata
status-playlist-sort-failed = Impossibile ordinare la playlist
status-library-saved = Salvato nella raccolta
status-library-removed = Rimosso dalla raccolta
status-speed-dial-pinned = Fissato in Ascolta di nuovo
status-speed-dial-unpinned = Sbloccato da Ascolta di nuovo
status-unsubscribed = Iscrizione annullata
status-subscribe-failed = Impossibile iscriversi
status-unsubscribe-failed = Impossibile annullare l’iscrizione
status-removed-liked = Rimosso dai brani che ti piacciono
status-download-already = Già scaricato
status-age-restricted = ha limiti di età
status-upload-premium = i brani caricati richiedono YouTube Music Premium in questa app per ora
# { $shown } is { $count } written short: "1.2M".
status-plays = { $count ->
    [one] { $shown } riproduzione
   *[other] { $shown } riproduzioni
}
status-subscribers = { $count ->
    [one] { $shown } iscritto
   *[other] { $shown } iscritti
}
status-monthly-audience = { $count ->
    [one] { $shown } ascoltatore mensile
   *[other] { $shown } ascoltatori mensili
    }
discord-view-artist = Vai all’artista
discord-view-album = Vai all’album
status-settings-exported = Impostazioni esportate
status-settings-export-failed = Impossibile esportare le impostazioni: { $error }
status-settings-imported = Impostazioni importate. Riavvio…
status-settings-not-a-settings-file = Non è un file di impostazioni di questa app, oppure è danneggiato. Non è stato cambiato nulla.
status-settings-from-newer-app = Quelle impostazioni sono di una versione più recente dell’app. Aggiornala prima. Non è stato cambiato nulla.
status-settings-file-empty = Quel file di impostazioni non contiene impostazioni. Non è stato cambiato nulla.
status-settings-file-unreadable = Impossibile leggere quel file. Non è stato cambiato nulla.
status-settings-bad-value = Quel file di impostazioni ha un valore che l’app non può usare per «{ $setting }». Non è stato cambiato nulla.
