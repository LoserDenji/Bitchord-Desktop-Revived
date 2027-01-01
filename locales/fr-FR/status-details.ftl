### App interface.

status-waiting-transfer = En attente de la fin du transfert des titres aimés…
status-playlist-created = Playlist créée
status-playlist-added = Ajouté à la playlist
status-added-playlists =
    { $count ->
        [one] Ajouté à la playlist
       *[other] Ajouté à { $count } playlists
    }
status-removed-playlists =
    { $count ->
        [one] Retiré de la playlist
       *[other] Retiré de { $count } playlists
    }
status-playlist-updated = Playlist mise à jour
status-playlists-updated = Playlists mises à jour
status-picture-unreadable = Impossible de lire cette image. Essayez un JPEG, PNG ou WebP.
status-playlist-sorted = Playlist triée
status-playlist-sort-failed = Impossible de trier la playlist
status-library-saved = Enregistré dans la bibliothèque
status-library-removed = Retiré de la bibliothèque
status-speed-dial-pinned = Épinglé dans Réécouter
status-speed-dial-unpinned = Désépinglé de Réécouter
status-unsubscribed = Abonnement annulé
status-subscribe-failed = Impossible de s’abonner
status-unsubscribe-failed = Impossible d’annuler l’abonnement
status-removed-liked = Retiré des titres aimés
status-download-already = Déjà téléchargé
status-age-restricted = soumis à une limite d’âge
status-upload-premium = les titres importés nécessitent YouTube Music Premium dans cette application pour l’instant
# { $shown } is { $count } written short: "1.2M".
status-plays = { $count ->
    [one] { $shown } lecture
   *[other] { $shown } lectures
}
status-subscribers = { $count ->
    [one] { $shown } abonné
   *[other] { $shown } abonnés
}
status-monthly-audience = { $count ->
    [one] { $shown } auditeur mensuel
   *[other] { $shown } auditeurs mensuels
    }
discord-view-artist = Aller à l’artiste
discord-view-album = Aller à l’album
status-settings-exported = Paramètres exportés
status-settings-export-failed = Impossible d’exporter les paramètres : { $error }
status-settings-imported = Paramètres importés. Redémarrage…
status-settings-not-a-settings-file = Ce n’est pas un fichier de paramètres de cette application, ou il est endommagé. Rien n’a été modifié.
status-settings-from-newer-app = Ces paramètres viennent d’une version plus récente de l’application. Mettez-la à jour d’abord. Rien n’a été modifié.
status-settings-file-empty = Ce fichier de paramètres ne contient aucun paramètre. Rien n’a été modifié.
status-settings-file-unreadable = Impossible de lire ce fichier. Rien n’a été modifié.
status-settings-bad-value = Ce fichier de paramètres a une valeur que l’application ne peut pas utiliser pour « { $setting } ». Rien n’a été modifié.
