### App interface.

status-waiting-transfer = Wachten tot de overdracht klaar is met gelikete nummers…
status-playlist-created = Afspeellijst gemaakt
status-playlist-added = Toegevoegd aan afspeellijst
status-added-playlists =
    { $count ->
        [one] Toegevoegd aan afspeellijst
       *[other] Toegevoegd aan { $count } afspeellijsten
    }
status-removed-playlists =
    { $count ->
        [one] Uit afspeellijst verwijderd
       *[other] Uit { $count } afspeellijsten verwijderd
    }
status-playlist-updated = Afspeellijst bijgewerkt
status-playlists-updated = Afspeellijsten bijgewerkt
status-picture-unreadable = Kan die afbeelding niet lezen. Probeer een JPEG, PNG of WebP.
status-playlist-sorted = Afspeellijst gesorteerd
status-playlist-sort-failed = Afspeellijst sorteren mislukt
status-library-saved = Opgeslagen in bibliotheek
status-library-removed = Uit bibliotheek verwijderd
status-speed-dial-pinned = Vastgemaakt aan Opnieuw luisteren
status-speed-dial-unpinned = Losgemaakt van Opnieuw luisteren
status-unsubscribed = Abonnement opgezegd
status-subscribe-failed = Abonneren is mislukt
status-unsubscribe-failed = Abonnement opzeggen is mislukt
status-removed-liked = Uit gelikete nummers verwijderd
status-download-already = Al gedownload
status-age-restricted = heeft een leeftijdsbeperking
status-upload-premium = geüploade nummers vereisen voorlopig YouTube Music Premium in deze app
# { $shown } is { $count } written short: "1.2M".
status-plays = { $count ->
    [one] { $shown } weergave
   *[other] { $shown } weergaven
}
status-subscribers = { $count ->
    [one] { $shown } abonnee
   *[other] { $shown } abonnees
}
status-monthly-audience = { $count ->
    [one] { $shown } maandelijkse luisteraar
   *[other] { $shown } maandelijkse luisteraars
    }
discord-view-artist = Naar artiest
discord-view-album = Naar album
status-settings-exported = Instellingen geëxporteerd
status-settings-export-failed = Kan de instellingen niet exporteren: { $error }
status-settings-imported = Instellingen geïmporteerd. Herstarten…
status-settings-not-a-settings-file = Dat is geen instellingenbestand van deze app, of het is beschadigd. Er is niets gewijzigd.
status-settings-from-newer-app = Die instellingen komen van een nieuwere versie van de app. Werk die eerst bij. Er is niets gewijzigd.
status-settings-file-empty = Dat instellingenbestand bevat geen instellingen. Er is niets gewijzigd.
status-settings-file-unreadable = Kan dat bestand niet lezen. Er is niets gewijzigd.
status-settings-bad-value = Dat instellingenbestand heeft een waarde die de app niet kan gebruiken voor ‘{ $setting }’. Er is niets gewijzigd.
