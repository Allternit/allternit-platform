package com.allternit.feature.shell.interpret

/** Primary voice-stage controls use the saved language; no literacy test or model setup. */
internal fun interpretLabel(language: String, key: String): String {
    val keys = listOf("Interpret", "Home", "Show", "Talk", "Share", "Finish", "Send", "Read", "Explain", "Translate", "Follow up", "Pause speech", "Stop output", "Ask about this", "Speak a question, show something, or share it here.")
    val values = when (language) {
        "so" -> listOf("Fasiraad", "Hoyga", "Tus", "Hadal", "La wadaag", "Dhammee", "Dir", "Akhri", "Sharax", "Turjun", "Su’aal kale", "Haki codka", "Jooji codka", "Wax ka weydii tan", "Su’aal ku hadal, wax tus, ama halkan la wadaag.")
        "am" -> listOf("ትርጉም", "መነሻ", "አሳይ", "ተናገር", "አጋራ", "ጨርስ", "ላክ", "አንብብ", "አብራራ", "ተርጉም", "ተጨማሪ ጥያቄ", "ድምፅ አቁም", "ድምፅ አቋርጥ", "ስለዚህ ጠይቅ", "ጥያቄ ተናገር፣ አንድ ነገር አሳይ ወይም እዚህ አጋራ።")
        "om" -> listOf("Hiika", "Mana", "Agarsiisi", "Dubbadhu", "Qoodi", "Xumuri", "Ergi", "Dubbisi", "Ibsi", "Hiiki", "Gaaffii dabalataa", "Sagalee tursiisi", "Sagalee dhaabi", "Waa’ee kanaa gaafadhu", "Gaaffii dubbadhu, waan tokko agarsiisi ykn asitti qoodi.")
        "ar" -> listOf("تفسير", "الرئيسية", "اعرض", "تحدث", "شارك", "إنهاء", "إرسال", "اقرأ", "اشرح", "ترجم", "سؤال آخر", "إيقاف مؤقت للصوت", "إيقاف الصوت", "اسأل عن هذا", "تحدث بسؤال، أو اعرض شيئًا، أو شاركه هنا.")
        "es" -> listOf("Interpretar", "Inicio", "Mostrar", "Hablar", "Compartir", "Terminar", "Enviar", "Leer", "Explicar", "Traducir", "Otra pregunta", "Pausar voz", "Detener voz", "Pregunta sobre esto", "Haz una pregunta, muestra algo o compártelo aquí.")
        else -> return interpretExtraLabel(language, key)
    }
    val index = keys.indexOf(key)
    return if (index >= 0) values[index] else interpretExtraLabel(language, key)
}

private val extraKeys = listOf("Stop listening", "Resume speech", "Refresh", "Recover request", "Retry removal", "New conversation", "Delete conversation", "Leave conversation", "Remove participant", "Confirm", "Cancel", "Details", "View source", "Play original video", "Your words", "Incoming words", "Source contents", "Response", "Check the source.", "Listen", "Camera", "Photos or video", "Document or screenshot", "Show something", "Your language", "Paused. Your sources are kept.", "Please allow microphone access in Android Settings, or type your question.", "Please allow camera access in Android Settings, or choose a photo.", "Working… Your sources are kept.", "Please try again or open Details.", "Voice is not ready for this language. You can still type.", "Access will be revoked. This cannot be undone.")
private val extras = mapOf(
    "so" to listOf("Jooji dhegeysiga", "Sii wad codka", "Cusboonaysii", "Soo celi codsiga", "Mar kale ka saar", "Wadahadal cusub", "Tirtir wadahadalka", "Ka bax wadahadalka", "Ka saar qofka", "Xaqiiji", "Jooji", "Faahfaahin", "Eeg isha", "Daawo fiidyowga asalka ah", "Hadalkaaga", "Hadalka soo socda", "Qoraalka isha", "Jawaab", "Hubi isha.", "Dhageyso", "Kaamiro", "Sawirro ama fiidyow", "Dukumenti ama sawir shaashad", "Wax tus", "Luqaddaada", "Waa la hakiyey. Ilahaagu way kaydsan yihiin.", "Oggolow makarafoonka Settings-ka Android, ama qor su’aashaada.", "Oggolow kaamirada Settings-ka Android, ama dooro sawir.", "Waa la shaqaynayaa… Ilahaagu way kaydsan yihiin.", "Mar kale isku day ama fur Faahfaahin.", "Codku diyaar uma aha luqaddan. Weli waad qori kartaa.", "Gelitaanka waa la joojinayaa. Lama celin karo."),
    "am" to listOf("ማዳመጥ አቁም", "ድምፅ ቀጥል", "አድስ", "ጥያቄውን መልስ", "ማስወገድ ድገም", "አዲስ ውይይት", "ውይይት ሰርዝ", "ከውይይት ውጣ", "ተሳታፊ አስወግድ", "አረጋግጥ", "ሰርዝ", "ዝርዝር", "ምንጭ አሳይ", "ዋናውን ቪዲዮ አጫውት", "የእርስዎ ቃላት", "የገቡ ቃላት", "የምንጩ ይዘት", "መልስ", "ምንጩን ያረጋግጡ።", "አዳምጥ", "ካሜራ", "ፎቶ ወይም ቪዲዮ", "ሰነድ ወይም የማያ ገጽ ፎቶ", "አንድ ነገር አሳይ", "የእርስዎ ቋንቋ", "ቆሟል። ምንጮችዎ ተቀምጠዋል።", "በAndroid ቅንብሮች ማይክሮፎን ይፍቀዱ ወይም ጥያቄዎን ይጻፉ።", "በAndroid ቅንብሮች ካሜራ ይፍቀዱ ወይም ፎቶ ይምረጡ።", "በመስራት ላይ… ምንጮችዎ ተቀምጠዋል።", "እንደገና ይሞክሩ ወይም ዝርዝር ይክፈቱ።", "ድምፅ ለዚህ ቋንቋ ዝግጁ አይደለም። መጻፍ ይችላሉ።", "መዳረሻ ይሰረዛል። ይህ ሊመለስ አይችልም።"),
    "om" to listOf("Dhaggeeffachuu dhaabi", "Sagalee itti fufi", "Haaromsi", "Gaaffii deebisi", "Irra deebi’ii haqi", "Marii haaraa", "Marii haqi", "Marii keessaa ba’i", "Hirmaataa haqi", "Mirkaneessi", "Dhiisi", "Bal’ina", "Madda ilaali", "Viidiyoo jalqabaa bani", "Jecha kee", "Jecha dhufu", "Qabiyyee madda", "Deebii", "Madda mirkaneessi.", "Dhaggeeffadhu", "Kaameraa", "Suuraa ykn viidiyoo", "Galmee ykn suuraa iskiriinii", "Waan tokko agarsiisi", "Afaan kee", "Dhaabbateera. Maddoonni kee eegamaniiru.", "Settings Android keessatti maayikiroofonii eeyyami ykn gaaffii kee barreessi.", "Settings Android keessatti kaameraa eeyyami ykn suuraa filadhu.", "Hojjetamaa jira… Maddoonni kee eegamaniiru.", "Irra deebi’ii yaali ykn Bal’ina bani.", "Sagaleen afaan kanaaf qophaa’aa miti. Barreessuu ni dandeessa.", "Hayyamni ni haqama. Kun deebi’uu hin danda’u."),
    "ar" to listOf("إيقاف الاستماع", "استئناف الصوت", "تحديث", "استعادة الطلب", "إعادة محاولة الإزالة", "محادثة جديدة", "حذف المحادثة", "مغادرة المحادثة", "إزالة المشارك", "تأكيد", "إلغاء", "التفاصيل", "عرض المصدر", "تشغيل الفيديو الأصلي", "كلماتك", "الكلمات الواردة", "محتوى المصدر", "الإجابة", "تحقق من المصدر.", "استمع", "الكاميرا", "صور أو فيديو", "مستند أو لقطة شاشة", "اعرض شيئًا", "لغتك", "متوقف مؤقتًا. تم الاحتفاظ بمصادرك.", "اسمح بالميكروفون في إعدادات Android أو اكتب سؤالك.", "اسمح بالكاميرا في إعدادات Android أو اختر صورة.", "جارٍ العمل… تم الاحتفاظ بمصادرك.", "حاول مجددًا أو افتح التفاصيل.", "الصوت غير جاهز لهذه اللغة. يمكنك الكتابة.", "سيتم إلغاء الوصول. لا يمكن التراجع عن ذلك."),
    "es" to listOf("Dejar de escuchar", "Reanudar voz", "Actualizar", "Recuperar solicitud", "Reintentar eliminación", "Nueva conversación", "Eliminar conversación", "Salir de la conversación", "Quitar participante", "Confirmar", "Cancelar", "Detalles", "Ver fuente", "Reproducir video original", "Tus palabras", "Palabras recibidas", "Contenido original", "Respuesta", "Revisa la fuente.", "Escuchar", "Cámara", "Fotos o video", "Documento o captura", "Muestra algo", "Tu idioma", "En pausa. Tus fuentes se conservan.", "Permite el micrófono en Ajustes de Android o escribe tu pregunta.", "Permite la cámara en Ajustes de Android o elige una foto.", "Trabajando… Tus fuentes se conservan.", "Inténtalo de nuevo o abre Detalles.", "La voz no está lista en este idioma. Puedes escribir.", "Se revocará el acceso. No se puede deshacer.")
)
internal fun interpretExtraLabel(language: String, key: String): String {
    val i = extraKeys.indexOf(key)
    return if (i >= 0) extras[language]?.getOrNull(i) ?: key else key
}
internal fun interpretNotice(language: String, message: String, details: Boolean): String {
    if (details) return message
    if (message.startsWith("Live connection ready") || message.startsWith("Utterance received") || message.startsWith("Source attached")) {
        return when(language) { "so" -> "Diyaar. Waad hadli kartaa."; "am" -> "ዝግጁ ነው። መናገር ይችላሉ።"; "om" -> "Qophaa’eera. Dubbachuu dandeessa."; "ar" -> "جاهز. يمكنك التحدث."; "es" -> "Listo. Puedes hablar."; else -> "Ready. You can speak." }
    }
    val key = when {
        message.startsWith("Microphone access") -> "Please allow microphone access in Android Settings, or type your question."
        message.startsWith("Camera access") -> "Please allow camera access in Android Settings, or choose a photo."
        message.startsWith("Paused") || message.startsWith("Playback interrupted") || message.startsWith("Input stopped") -> "Paused. Your sources are kept."
        message.contains("Finishing") || message.startsWith("Two turns") -> "Working… Your sources are kept."
        message.startsWith("unsupported") || message.startsWith("unconfigured") || message.startsWith("unverified") -> "Voice is not ready for this language. You can still type."
        else -> "Please try again or open Details."
    }
    return interpretExtraLabel(language, key)
}
