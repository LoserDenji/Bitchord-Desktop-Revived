### App interface.

status-waiting-transfer = بانتظار انتهاء النقل للإضافة إلى الموسيقى التي أعجبتك…
status-playlist-created = تم إنشاء قائمة التشغيل
status-playlist-added = تمت الإضافة إلى قائمة التشغيل
status-added-playlists = { $count ->
    [zero] لم تُضف إلى أي قائمة تشغيل
    [one] تمت الإضافة إلى قائمة التشغيل
    [two] تمت الإضافة إلى قائمتَي تشغيل
    [few] تمت الإضافة إلى { $count } قوائم تشغيل
    [many] تمت الإضافة إلى { $count } قائمة تشغيل
   *[other] تمت الإضافة إلى { $count } قائمة تشغيل
    }
status-removed-playlists = { $count ->
    [zero] لم تُزل من أي قائمة تشغيل
    [one] تمت الإزالة من قائمة التشغيل
    [two] تمت الإزالة من قائمتَي تشغيل
    [few] تمت الإزالة من { $count } قوائم تشغيل
    [many] تمت الإزالة من { $count } قائمة تشغيل
   *[other] تمت الإزالة من { $count } قائمة تشغيل
    }
status-playlist-updated = تم تحديث قائمة التشغيل
status-playlists-updated = تم تحديث قوائم التشغيل
status-picture-unreadable = تعذّرت قراءة تلك الصورة. جرّب JPEG أو PNG أو WebP.
status-playlist-sorted = تم فرز قائمة التشغيل
status-playlist-sort-failed = تعذّر فرز قائمة التشغيل
status-library-saved = تم الحفظ في المكتبة
status-library-removed = تمت الإزالة من المكتبة
status-speed-dial-pinned = تم التثبيت في استمع مجدداً
status-speed-dial-unpinned = أُلغي التثبيت من استمع مجدداً
status-unsubscribed = تم إلغاء الاشتراك
status-subscribe-failed = تعذّر الاشتراك
status-unsubscribe-failed = تعذّر إلغاء الاشتراك
status-removed-liked = تمت الإزالة من الأغاني التي أعجبتك
status-download-already = تم التنزيل مسبقاً
status-age-restricted = المحتوى مقيّد بفئة عمرية
status-upload-premium = تحتاج الأغاني المرفوعة إلى YouTube Music Premium في هذا التطبيق حالياً
# { $shown } is { $count } written short: "1.2M".
status-plays = { $count ->
    [zero] { $shown } استماع
    [one] استماع واحد
    [two] استماعان
    [few] { $shown } استماعات
    [many] { $shown } استماعاً
   *[other] { $shown } استماع
}
status-subscribers = { $count ->
    [zero] { $shown } مشترك
    [one] مشترك واحد
    [two] مشتركان
    [few] { $shown } مشتركين
    [many] { $shown } مشتركاً
   *[other] { $shown } مشترك
}
status-monthly-audience = { $count ->
    [zero] { $shown } مستمع شهري
    [one] مستمع شهري واحد
    [two] مستمعان شهريان
    [few] { $shown } مستمعين شهريين
    [many] { $shown } مستمعاً شهرياً
   *[other] { $shown } مستمع شهري
    }
discord-view-artist = عرض الفنّان
discord-view-album = عرض الألبوم
status-settings-exported = تم تصدير الإعدادات
status-settings-export-failed = تعذّر تصدير الإعدادات: { $error }
status-settings-imported = تم استيراد الإعدادات. جارٍ إعادة التشغيل…
status-settings-not-a-settings-file = هذا ليس ملف إعدادات من هذا التطبيق، أو أنه تالف. لم يتغيّر شيء.
status-settings-from-newer-app = تلك الإعدادات من إصدار أحدث من التطبيق. حدّثه أولاً. لم يتغيّر شيء.
status-settings-file-empty = لا يحتوي ملف الإعدادات ذلك على إعدادات. لم يتغيّر شيء.
status-settings-file-unreadable = تعذّرت قراءة ذلك الملف. لم يتغيّر شيء.
status-settings-bad-value = يحتوي ملف الإعدادات ذلك على قيمة لا يستطيع التطبيق استخدامها لـ «{ $setting }». لم يتغيّر شيء.
