recap-month-2 = Feb
recap-month-3 = Mar
recap-month-4 = Abr
recap-month-5 = May
recap-month-6 = Jun
recap-month-7 = Jul
recap-month-8 = Ago
recap-month-9 = Sep
recap-month-10 = Oct
recap-month-11 = Nov
recap-month-12 = Dic
recap-date = { $day } { $month }
recap-date-year = { $day } { $month } { $year }
recap-date-range = { $from } – { $to }
recap-hour-am = { $h ->
        [12] 00:00
        [10] 10:00
        [11] 11:00
       *[other] 0{ $h }:00
    }
recap-hour-pm = { $h ->
        [1] 13:00
        [2] 14:00
        [3] 15:00
        [4] 16:00
        [5] 17:00
        [6] 18:00
        [7] 19:00
        [8] 20:00
        [9] 21:00
        [10] 22:00
        [11] 23:00
       *[other] { $h }:00
    }
recap-period-week = Últimos 7 días
recap-period-month = Últimos 30 días
recap-period-all = Todo el tiempo
recap-source-album = Álbumes
recap-source-playlist = Listas
recap-source-artist = Artistas
recap-source-queue = Cola
recap-source-history = Historial
recap-source-downloads = Descargas
recap-source-uploads = Subidas
recap-source-other = Otros sitios
recap-look = Estilo
recap-format-discord = Discord
recap-format-cassette = Casete
recap-format-poster = Festival
recap-format-mosaic = Mosaico de portadas
recap-format-fingerprint = Vinilo
recap-look-cover = Desde la portada
recap-look-paper = Papel cálido
recap-look-obsidian = Obsidiana mono
recap-look-emerald = Esmeralda profundo
recap-card-hours =
    { $hours ->
        [one] 1 hora
       *[other] { $shown } horas
    }
recap-card-hours-short = { $hours } h
recap-card-side-a = Cara A
recap-card-side-b = Cara B
recap-card-heard-in = { $time } escuchados · { $period }
recap-card-blank-tape = Todavía no hay nada en esta cinta
recap-top-artists = Artistas más escuchados
recap-top-songs = Canciones más escuchadas
recap-card-led-by = encabezado por { $artist }
recap-card-record = Un surco por cada día de la semana, más grueso donde más escuchaste
recap-card-loudest = Más activo a las { $hour }
recap-hours-unit =
    { $n ->
        [one] hora
       *[other] horas
    }
recap-minutes-unit =
    { $n ->
        [one] minuto
       *[other] minutos
    }
recap-card-heard-to-end = de reproducciones escuchadas hasta el final
recap-slide-time = Tu tiempo
recap-slide-artist = Tu artista n.º 1
recap-slide-rhythm = Tu ritmo
recap-slide-top = Tu top cinco
recap-story-time-kicker =
    { $period ->
        [week] En los últimos 7 días escuchaste
        [month] En los últimos 30 días escuchaste
        [year] En { $year } escuchaste
       *[all] Hasta ahora has escuchado
    }
recap-story-hours-and-minutes =
    { $h ->
        [one] hora
       *[other] horas
    } y { $m ->
        [one] 1 minuto
       *[other] { $m } minutos
    }
recap-story-time-line =
    Son { $daily } al día, con música en { $active } de { $days ->
        [one] 1 día
       *[other] { $days } días
    }.
recap-story-no-artist = Todavía no ha destacado ningún artista. Sigue escuchando.
recap-story-artist-share =
    Es un { $share } de todo lo que escuchaste { $period ->
        [week] en los últimos 7 días
        [month] en los últimos 30 días
        [year] en { $year }
       *[all] hasta ahora
    }.
recap-story-top-song =
    Sobre todo { $title }: { $plays ->
        [one] 1 reproducción
       *[other] { $plays } reproducciones
    }
recap-story-stride = Tu momento más activo es
recap-story-no-rhythm = Tu ritmo aparecerá cuando hayas escuchado un poco más.
recap-story-late = de madrugada, de 22:00 a 4:00
recap-story-daytime = durante el día, de 8:00 a 18:00
recap-story-in-full =
    { $period ->
        [week] Tus últimos 7 días al completo
        [month] Tus últimos 30 días al completo
        [year] Tu { $year } al completo
       *[all] Tu historial al completo
    }
recap-story-with-2 = Encabezado por { $a } y { $b }.
recap-story-with-3 = Encabezado por { $a }, { $b } y { $c }.
recap-story-total = { $time } · { $songs } · { $plays }
recap-story-back = Diapositiva anterior
recap-story-next = Diapositiva siguiente
recap-story-close = Cerrar
recap-save-slide = Guardar diapositiva como PNG
recap-copy-png = Copiar PNG
recap-save-png = Guardar PNG
recap-save-as = Guardar como…
recap-save-note = Guardar PNG guarda la imagen en tu carpeta Imágenes.
recap-saving = Guardando…
recap-making = Creando la imagen…
recap-copied = Imagen copiada
recap-saved = Guardado { $name }
recap-save-failed = No se pudo guardar la imagen: { $error }
recap-no-pictures-folder = no hay carpeta de Imágenes
recap-nothing = Nada reproducido
recap-heard-through = Nunca saltadas
recap-heard-through-note = Reproducidas { $plays } veces o más, hasta el final cada vez
recap-when = Cuándo escuchas
recap-peak-hours = Horas punta
recap-biggest-day = Día más activo
recap-longest-streak = Racha más larga
recap-longest-streak-tip =
    Días seguidos con algo reproducido. Ahora mismo: { $n ->
        [one] 1 día
       *[other] { $n } días
    }
recap-finish-rate = Escuchadas hasta el final
recap-finish-rate-tip = Reproducciones que llegaron al final de la canción
recap-skip-rate = Saltadas
recap-skip-rate-tip = Reproducciones que pasaste en menos de 30 segundos
recap-started-from = Iniciadas sobre todo desde
recap-monday = Lunes
recap-tuesday = Martes
recap-wednesday = Miércoles
recap-thursday = Jueves
recap-friday = Viernes
recap-saturday = Sábado
recap-sunday = Domingo
recap-mon = Lun
recap-tue = Mar
recap-wed = Mié
recap-thu = Jue
recap-fri = Vie
recap-sat = Sáb
recap-sun = Dom
recap-heat-tip = { $day }, { $from } – { $to }
recap-songs =
    { $n ->
        [one] 1 canción
       *[other] { $shown } canciones
    }
recap-minutes-short = { $m } min
recap-hours-minutes-short = { $h } h { $m } min
recap-percent = { $n }%
recap-plays =
    { $n ->
        [one] 1 reproducción
       *[other] { $shown } reproducciones
    }
recap-days =
    { $n ->
        [one] 1 día
       *[other] { $n } días
    }
recap-month-1 = Ene
recap-album-by = { $artist } · { $plays }
recap-by-day = Día a día
recap-by-week = Semana a semana
recap-by-month = Mes a mes
recap-mostly = Sobre todo { $name }
recap-minutes =
    { $n ->
        [one] 1 minuto
       *[other] { $n } minutos
    }
recap-led-by = de música, encabezada por { $artist }.
recap-of-music = de música.
recap-most-played =
    Volviste a { $song } { $plays ->
        [one] una vez
       *[other] { $shown } veces
    }.
recap-a-day = { $time } al día
recap-more-than =
    un { $share } más que { $period ->
        [week] en los 7 días anteriores
        [month] en los 30 días anteriores
       *[year] por estas fechas el año pasado
    }
recap-less-than =
    un { $share } menos que { $period ->
        [week] en los 7 días anteriores
        [month] en los 30 días anteriores
       *[year] por estas fechas el año pasado
    }
recap-times-as-much =
    aproximadamente { $times ->
        [2] el doble
       *[other] { $times } veces más
    } que { $period ->
        [week] en los 7 días anteriores
        [month] en los 30 días anteriores
       *[year] por estas fechas el año pasado
    }
recap-same-as =
    más o menos lo mismo que { $period ->
        [week] en los 7 días anteriores
        [month] en los 30 días anteriores
       *[year] por estas fechas el año pasado
    }
recap-active-days =
    música en { $active } de { $days ->
        [one] 1 día
       *[other] { $days } días
    }
recap-error = No se pudo leer el historial de reproducción
recap-empty = Todavía no se ha reproducido nada en este periodo
recap-empty-all = Todavía no se ha reproducido nada
recap-empty-desc = Tu Resumen se va llenando a medida que escuchas en este ordenador. Una canción de 30 segundos o más cuenta como reproducción cuando has oído la mitad o 4 minutos.
recap-empty-go = Buscar algo para reproducir
recap-all-time = Todo el tiempo
recap-this-account = Esta cuenta
recap-this-computer = Todos en este PC
recap-play-story = Ver la historia
recap-share-card = Compartir tarjeta
nav-recap = Resumen
recap-7-days = 7 días
recap-30-days = 30 días
recap-this-year = Este año
