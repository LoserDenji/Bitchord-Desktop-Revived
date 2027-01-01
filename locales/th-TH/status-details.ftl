### App interface.

status-waiting-transfer = กำลังรอการถ่ายโอนเพื่อเพิ่มไปยังเพลงที่ชอบให้เสร็จสิ้น...
status-playlist-created = สร้างเพลย์ลิสต์แล้ว
status-playlist-added = เพิ่มไปยังเพลย์ลิสต์แล้ว
status-added-playlists =
    { $count ->
       *[other] เพิ่มใน { $count } เพลย์ลิสต์แล้ว
    }
status-removed-playlists =
    { $count ->
       *[other] ลบออกจาก { $count } เพลย์ลิสต์แล้ว
    }
status-playlist-updated = อัปเดตเพลย์ลิสต์แล้ว
status-playlists-updated = อัปเดตเพลย์ลิสต์แล้ว
status-picture-unreadable = ไม่สามารถอ่านรูปภาพนั้นได้ ลองใช้ JPEG, PNG หรือ WebP
status-playlist-sorted = จัดเรียงเพลย์ลิสต์แล้ว
status-playlist-sort-failed = ไม่สามารถจัดเรียงเพลย์ลิสต์ได้
status-library-saved = บันทึกลงในห้องสมุดแล้ว
status-library-removed = ลบออกจากห้องสมุดแล้ว
status-speed-dial-pinned = ปักหมุดไว้ที่โปรดฟังอีกครั้ง
status-speed-dial-unpinned = เลิกปักหมุดจากโปรดฟังอีกครั้ง
status-unsubscribed = ยังไม่ได้ติดตาม
status-subscribe-failed = ไม่สามารถสมัครรับข้อมูลได้
status-unsubscribe-failed = ไม่สามารถยกเลิกการสมัครได้
status-removed-liked = ลบออกจากเพลงที่ชอบ
status-download-already = ดาวน์โหลดแล้ว
status-age-restricted = มีการจำกัดอายุ
status-upload-premium = เพลงที่อัปโหลดต้องใช้ YouTube Music Premium ในแอปนี้ในตอนนี้
# { $shown } is { $count } written short: "1.2M".
status-plays = { $shown } ครั้งที่เล่น
status-subscribers = ผู้ติดตาม { $shown } คน
status-monthly-audience = { $count ->
   *[other] ผู้ฟังรายเดือน { $shown } คน
    }
discord-view-artist = ดูศิลปิน
discord-view-album = ดูอัลบั้ม
status-settings-exported = ส่งออกการตั้งค่าแล้ว
status-settings-export-failed = ส่งออกการตั้งค่าไม่ได้: { $error }
status-settings-imported = นำเข้าการตั้งค่าแล้ว กำลังเปิดใหม่…
status-settings-not-a-settings-file = นั่นไม่ใช่ไฟล์การตั้งค่าจากแอปนี้ หรือไฟล์เสียหาย ไม่มีอะไรถูกเปลี่ยน
status-settings-from-newer-app = การตั้งค่านั้นมาจากแอปเวอร์ชันใหม่กว่า โปรดอัปเดตก่อน ไม่มีอะไรถูกเปลี่ยน
status-settings-file-empty = ไฟล์การตั้งค่านั้นไม่มีการตั้งค่า ไม่มีอะไรถูกเปลี่ยน
status-settings-file-unreadable = อ่านไฟล์นั้นไม่ได้ ไม่มีอะไรถูกเปลี่ยน
status-settings-bad-value = ไฟล์การตั้งค่านั้นมีค่าที่แอปใช้ไม่ได้สำหรับ “{ $setting }” ไม่มีอะไรถูกเปลี่ยน
