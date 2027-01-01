recap-month-2 = лют
recap-month-3 = бер
recap-month-4 = кві
recap-month-5 = тра
recap-month-6 = чер
recap-month-7 = лип
recap-month-8 = сер
recap-month-9 = вер
recap-month-10 = жов
recap-month-11 = лис
recap-month-12 = гру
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
recap-period-week = Останні 7 днів
recap-period-month = Останні 30 днів
recap-period-all = За весь час
recap-source-album = Альбоми
recap-source-playlist = Плейлісти
recap-source-artist = Виконавці
recap-source-queue = Черга
recap-source-history = Історія
recap-source-downloads = Завантаження
recap-source-uploads = Завантажені файли
recap-source-other = Інше
recap-look = Вигляд
recap-format-discord = Discord
recap-format-cassette = Касета
recap-format-poster = Фестиваль
recap-format-mosaic = Карта обкладинок
recap-format-fingerprint = Платівка
recap-look-cover = З обкладинки
recap-look-paper = Теплий папір
recap-look-obsidian = Обсидіан моно
recap-look-emerald = Глибокий смарагд
recap-card-hours =
    { $hours ->
        [one] 1 година
        [few] { $shown } години
        [many] { $shown } годин
       *[other] { $shown } годин
    }
recap-card-hours-short = { $hours } год
recap-card-side-a = Сторона A
recap-card-side-b = Сторона B
recap-card-heard-in = Прослухано { $time } · { $period }
recap-card-blank-tape = На цій касеті ще нічого немає
recap-top-artists = Топ виконавців
recap-top-songs = Топ пісень
recap-card-led-by = на чолі з { $artist }
recap-card-record = Доріжка для кожного дня тижня — товща там, де ви слухали більше
recap-card-loudest = Найгучніше о { $hour }
recap-hours-unit =
    { $n ->
        [one] година
        [few] години
        [many] годин
       *[other] годин
    }
recap-minutes-unit =
    { $n ->
        [one] хвилина
        [few] хвилини
        [many] хвилин
       *[other] хвилин
    }
recap-card-heard-to-end = відтворень дослухано до кінця
recap-slide-time = Ваш час
recap-slide-artist = Ваш виконавець № 1
recap-slide-rhythm = Ваш ритм
recap-slide-top = Ваша п’ятірка найкращих
recap-story-time-kicker =
    { $period ->
        [week] За останні 7 днів ви прослухали
        [month] За останні 30 днів ви прослухали
        [year] У { $year } році ви слухали
       *[all] Поки що ви слухали
    }
recap-story-hours-and-minutes =
    { $h ->
        [one] година
        [few] години
        [many] годин
       *[other] годин
    } і { $m ->
        [one] 1 хвилина
        [few] { $m } хвилини
        [many] { $m } хвилин
       *[other] { $m } хвилин
    }
recap-story-time-line =
    Це { $daily } на день, із музикою { $active } з { $days ->
        [one] 1 дня
        [few] { $days } днів
        [many] { $days } днів
       *[other] { $days } днів
    }.
recap-story-no-artist = Жоден виконавець ще не виокремився. Продовжуйте слухати.
recap-story-artist-share =
    Це { $share } усього, що ви слухали { $period ->
        [week] за останні 7 днів
        [month] за останні 30 днів
        [year] у { $year } році
       *[all] до цього часу
    }.
recap-story-top-song =
    Найчастіше «{ $title }»: { $plays ->
        [one] 1 відтворення
        [few] { $plays } відтворення
        [many] { $plays } відтворень
       *[other] { $plays } відтворень
    }
recap-story-stride = Найактивніше ви слухаєте о
recap-story-no-rhythm = Ваш ритм з’явиться, щойно ви послухаєте трохи більше.
recap-story-late = пізно вночі, з 22:00 до 04:00
recap-story-daytime = удень, з 08:00 до 18:00
recap-story-in-full =
    { $period ->
        [week] Ваші останні 7 днів повністю
        [month] Ваші останні 30 днів повністю
        [year] Ваш { $year } рік повністю
       *[all] Ваше прослуховування повністю
    }
recap-story-with-2 = На чолі з { $a } та { $b }.
recap-story-with-3 = На чолі з { $a }, { $b } та { $c }.
recap-story-total = { $time } · { $songs } · { $plays }
recap-story-back = Попередній слайд
recap-story-next = Наступний слайд
recap-story-close = Закрити
recap-save-slide = Зберегти слайд як PNG
recap-copy-png = Копіювати PNG
recap-save-png = Зберегти PNG
recap-save-as = Зберегти як…
recap-save-note = «Зберегти PNG» поміщає зображення до вашої папки «Зображення».
recap-saving = Збереження…
recap-making = Створення зображення…
recap-copied = Зображення скопійовано
recap-saved = Збережено { $name }
recap-save-failed = Не вдалося зберегти зображення: { $error }
recap-no-pictures-folder = папки «Зображення» не існує
recap-nothing = Нічого не слухали
recap-heard-through = Жодного пропуску
recap-heard-through-note = Прослухано { $plays } або більше разів, щоразу до самого кінця
recap-when = Коли ви слухаєте
recap-peak-hours = Пікові години
recap-biggest-day = Найактивніший день
recap-longest-streak = Найдовша серія
recap-longest-streak-tip =
    Дні поспіль із прослуховуванням. Зараз: { $n ->
        [one] 1 день
        [few] { $n } дні
        [many] { $n } днів
       *[other] { $n } днів
    }
recap-finish-rate = Дослухано до кінця
recap-finish-rate-tip = Прослуховування, що дійшли до кінця треку
recap-skip-rate = Пропущено
recap-skip-rate-tip = Прослуховування, які ви перемкнули протягом 30 секунд
recap-started-from = Найчастіше вмикали звідси
recap-monday = Понеділок
recap-tuesday = Вівторок
recap-wednesday = Середа
recap-thursday = Четвер
recap-friday = П’ятниця
recap-saturday = Субота
recap-sunday = Неділя
recap-mon = Пн
recap-tue = Вт
recap-wed = Ср
recap-thu = Чт
recap-fri = Пт
recap-sat = Сб
recap-sun = Нд
recap-heat-tip = { $day }, { $from } – { $to }
recap-songs =
    { $n ->
        [one] 1 пісня
        [few] { $shown } пісні
        [many] { $shown } пісень
       *[other] { $shown } пісень
    }
recap-minutes-short = { $m } хв
recap-hours-minutes-short = { $h } год { $m } хв
recap-percent = { $n }%
recap-plays =
    { $n ->
        [one] 1 відтворення
        [few] { $shown } відтворення
        [many] { $shown } відтворень
       *[other] { $shown } відтворень
    }
recap-days =
    { $n ->
        [one] 1 день
        [few] { $n } дні
        [many] { $n } днів
       *[other] { $n } днів
    }
recap-month-1 = січ
recap-album-by = { $artist } · { $plays }
recap-by-day = За днями
recap-by-week = За тижнями
recap-by-month = За місяцями
recap-mostly = Переважно { $name }
recap-minutes =
    { $n ->
        [one] 1 хвилина
        [few] { $n } хвилини
        [many] { $n } хвилин
       *[other] { $n } хвилин
    }
recap-led-by = музики, на чолі з { $artist }.
recap-of-music = музики.
recap-most-played =
    Ви поверталися до «{ $song }» { $plays ->
        [one] один раз
        [few] { $shown } рази
        [many] { $shown } разів
       *[other] { $shown } разів
    }.
recap-a-day = { $time } на день
recap-more-than =
    на { $share } більше, ніж { $period ->
        [week] за попередні 7 днів
        [month] за попередні 30 днів
       *[year] у цей час торік
    }
recap-less-than =
    на { $share } менше, ніж { $period ->
        [week] за попередні 7 днів
        [month] за попередні 30 днів
       *[year] у цей час торік
    }
recap-times-as-much =
    приблизно { $times ->
        [2] удвічі
       *[other] у { $times } разів
    } більше, ніж { $period ->
        [week] за попередні 7 днів
        [month] за попередні 30 днів
       *[year] у цей час торік
    }
recap-same-as =
    приблизно стільки ж, як { $period ->
        [week] за попередні 7 днів
        [month] за попередні 30 днів
       *[year] у цей час торік
    }
recap-active-days =
    музика звучала { $active } з { $days ->
        [one] 1 дня
        [few] { $days } днів
        [many] { $days } днів
       *[other] { $days } днів
    }
recap-error = Не вдалося прочитати історію прослуховування
recap-empty = За цей період ще нічого не слухали
recap-empty-all = Ще нічого не слухали
recap-empty-desc = Ваші підсумки заповнюються в міру того, як ви слухаєте музику на цьому комп’ютері. Трек тривалістю від 30 секунд зараховується як прослуховування, коли ви послухали його половину або 4 хвилини.
recap-empty-go = Знайти що послухати
recap-all-time = За весь час
recap-this-account = Цей обліковий запис
recap-this-computer = Усі на цьому ПК
recap-play-story = Відтворити історію
recap-share-card = Поділитися карткою
nav-recap = Підсумки
recap-7-days = 7 днів
recap-30-days = 30 днів
recap-this-year = Цього року
