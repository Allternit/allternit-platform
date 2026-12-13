import Foundation

/// Static UI copy. Community language review is required before release; these
/// labels never stand in for service-generated spoken translation.
enum InterpretText: Int, CaseIterable {
  case title, welcome, talk, finish, show, share, close, read, explain, source, answer, question
  case waiting, listening, paused, stop, cancel, retry, details, signIn, unavailable, permission,
    clearer
  case listen, slower, photos, camera, importFile, retained, attach, original, single, twoPeople,
    reconnect
  case invite, join, payBoth, otherLanguage, done, recorded, earlier
  func text(_ language: InterpretLanguage) -> String {
    let row: [String]
    switch language {
    case .en:
      row = [
        "Translation", "What would you like to understand?", "Talk", "Finish", "Show", "Share",
        "Close", "Read", "Explain", "Source contents", "Answer", "Ask about this source",
        "Working…", "Listening", "Paused", "Stop", "Cancel", "Try again", "Details", "Sign in",
        "Not available right now. Please try again.",
        "Allow microphone or camera access in iPhone Settings, or choose a file.",
        "Please show a clearer source.", "Listen", "Slower", "Photos or video", "Camera",
        "Import a file", "Sources stay with this conversation", "Attach source", "View original",
        "One person", "Two people", "Reconnect", "Invite", "Join",
        "I agree to pay for both directions", "Other person's language", "Done",
        "Record one phrase", "Earlier answers",
      ]
    case .so:
      row = [
        "Fasiraad", "Maxaad jeclaan lahayd inaad fahanto?", "Hadal", "Dhammaystir", "Tus", "Wadaag",
        "Xir", "Akhri", "Sharax", "Qoraalka asalka ah", "Jawaab", "Wax ka weydii arrintan",
        "Waa la diyaarinayaa…", "Waan ku dhegaysanayaa", "Waa la hakiyay", "Jooji", "Ka noqo",
        "Mar kale isku day", "Faahfaahin", "Soo gal", "Hadda lama heli karo. Mar kale isku day.",
        "Ka oggolow makarafoonka ama kamaradda dejimaha iPhone, ama dooro fayl.",
        "Fadlan tus il ka cad.", "Dhegayso", "Si tartiib ah", "Sawirro ama muuqaal", "Kamarad",
        "Soo geli fayl", "Ilaha waxay la joogaan wada hadalkan", "Ku dar isha", "Eeg asalka",
        "Hal qof", "Laba qof", "Dib u xidh", "Martiqaad", "Ku biir",
        "Waxaan oggolahay inaan bixiyo labada jiho", "Luqadda qofka kale", "Dhammaatay",
        "Duub hal weedh", "Jawaabihii hore",
      ]
    case .am:
      row = [
        "ትርጉም", "ምን መረዳት ይፈልጋሉ?", "ይናገሩ", "ጨርስ", "አሳይ", "አጋራ", "ዝጋ", "አንብብ", "አብራራ", "የመጀመሪያው ይዘት",
        "መልስ", "ስለዚህ ይጠይቁ", "በመስራት ላይ…", "በማዳመጥ ላይ", "ቆሟል", "አቁም", "ሰርዝ", "እንደገና ይሞክሩ", "ዝርዝሮች",
        "ይግቡ", "አሁን አይገኝም። እንደገና ይሞክሩ።", "በiPhone ቅንብሮች ማይክሮፎን ወይም ካሜራ ይፍቀዱ፣ ወይም ፋይል ይምረጡ።",
        "እባክዎ የበለጠ ግልጽ ምንጭ ያሳዩ።", "ያዳምጡ", "በዝግታ", "ፎቶ ወይም ቪዲዮ", "ካሜራ", "ፋይል አስገባ",
        "ምንጮቹ ከዚህ ውይይት ጋር ይቆያሉ", "ምንጭ አክል", "ዋናውን አሳይ", "አንድ ሰው", "ሁለት ሰዎች", "እንደገና አገናኝ", "ጋብዝ",
        "ተቀላቀል", "ለሁለቱም አቅጣጫዎች ለመክፈል እስማማለሁ", "የሌላው ሰው ቋንቋ", "ተጠናቋል", "አንድ ሐረግ ቅዳ", "ቀደምት መልሶች",
      ]
    case .om:
      row = [
        "Hiika", "Maal hubachuu barbaadda?", "Dubbadhu", "Xumuri", "Agarsiisi", "Qoodi", "Cufi",
        "Dubbisi", "Ibsi", "Qabiyyee jalqabaa", "Deebii", "Waa'ee kanaa gaafadhu",
        "Hojjetamaa jira…", "Dhaggeeffachaa jira", "Dhaabbateera", "Dhaabi", "Haqi",
        "Irra deebi'ii yaali", "Bal'ina", "Seeni", "Amma hin argamu. Irra deebi'ii yaali.",
        "Sajoo iPhone keessatti maayikiroofonii yookaan kaameraa hayyami, yookaan faayilii filadhu.",
        "Maaloo madda ifa ta'e agarsiisi.", "Dhaggeeffadhu", "Suuta", "Suuraa yookaan viidiyoo",
        "Kaameraa", "Faayilii galchi", "Maddoonni haasawa kana waliin turu", "Madda dabali",
        "Kan jalqabaa ilaali", "Nama tokko", "Namoota lama", "Irra deebi'ii wal qunnamsiisi",
        "Afeeri", "Makami", "Kallattii lamaaniif kaffaluuf walii galeera", "Afaan nama biraa",
        "Xumurame", "Hima tokko waraabi", "Deebiiwwan duraanii",
      ]
    case .ar:
      row = [
        "الترجمة", "ماذا تريد أن تفهم؟", "تحدث", "إنهاء", "أرني", "مشاركة", "إغلاق", "اقرأ", "اشرح",
        "محتوى المصدر", "الإجابة", "اسأل عن هذا المصدر", "جارٍ العمل…", "أستمع إليك", "متوقف مؤقتًا",
        "إيقاف", "إلغاء", "حاول مجددًا", "التفاصيل", "تسجيل الدخول", "غير متاح الآن. حاول مجددًا.",
        "اسمح بالميكروفون أو الكاميرا من إعدادات iPhone، أو اختر ملفًا.", "يرجى إظهار مصدر أوضح.",
        "استمع", "أبطأ", "صور أو فيديو", "الكاميرا", "استيراد ملف", "تبقى المصادر مع هذه المحادثة",
        "إرفاق المصدر", "عرض الأصل", "شخص واحد", "شخصان", "إعادة الاتصال", "دعوة", "انضمام",
        "أوافق على دفع تكلفة الاتجاهين", "لغة الشخص الآخر", "تم", "تسجيل عبارة واحدة",
        "الإجابات السابقة",
      ]
    case .es:
      row = [
        "Interpretar", "¿Qué te gustaría entender?", "Hablar", "Terminar", "Mostrar", "Compartir",
        "Cerrar", "Leer", "Explicar", "Contenido original", "Respuesta",
        "Pregunta sobre este contenido", "Procesando…", "Escuchando", "En pausa", "Detener",
        "Cancelar", "Reintentar", "Detalles", "Iniciar sesión",
        "No está disponible ahora. Inténtalo de nuevo.",
        "Permite el micrófono o la cámara en Ajustes del iPhone, o elige un archivo.",
        "Muestra una imagen más clara.", "Escuchar", "Más lento", "Fotos o video", "Cámara",
        "Importar archivo", "Las fuentes quedan en esta conversación", "Adjuntar fuente",
        "Ver original", "Una persona", "Dos personas", "Reconectar", "Invitar", "Unirse",
        "Acepto pagar ambos sentidos", "Idioma de la otra persona", "Listo", "Grabar una frase",
        "Respuestas anteriores",
      ]
    }
    return row[rawValue]
  }
}

// Draft human-help labels shared with web; fluent-speaker review required.
enum InterpretHumanText: String {
  case title, request, share, join, leave, cancel, none, waiting, agency
  func text(_ language: InterpretLanguage) -> String {
    switch language {
    case .en:
      let labels: [String: String] = ["title": "Human interpreter", "request": "Request an interpreter", "share": "Share this conversation and its sources with the assigned agency staff", "join": "Connect to interpreter", "leave": "Leave audio", "cancel": "Cancel interpreter request", "none": "No participating agency is listed yet.", "waiting": "Waiting for an interpreter to accept.", "agency": "Choose agency"]
      return labels[rawValue] ?? rawValue
    case .so:
      let labels: [String: String] = ["title": "Turjubaan", "request": "Codso turjubaan", "share": "La wadaag wada hadalkan iyo ilihiisa shaqaalaha loo xilsaaray", "join": "Ku xir turjubaanka", "leave": "Ka bax codka", "cancel": "Jooji codsiga turjubaanka", "none": "Weli ma jirto hay’ad ka qaybqaadanaysa.", "waiting": "Sug inta turjubaan aqbalayo.", "agency": "Dooro hay’ad"]
      return labels[rawValue] ?? rawValue
    case .am:
      let labels: [String: String] = ["title": "የሰው አስተርጓሚ", "request": "አስተርጓሚ ጠይቅ", "share": "ይህን ውይይት እና ምንጮቹን ለተመደቡት ሠራተኞች አጋራ", "join": "ከአስተርጓሚ ጋር ተገናኝ", "leave": "ከድምፅ ውጣ", "cancel": "ጥያቄውን ሰርዝ", "none": "ገና የሚሳተፍ ድርጅት የለም።", "waiting": "አስተርጓሚ እስኪቀበል ይጠብቁ።", "agency": "ድርጅት ምረጥ"]
      return labels[rawValue] ?? rawValue
    case .om:
      let labels: [String: String] = ["title": "Turjumaana namaa", "request": "Turjumaana gaafadhu", "share": "Marii kanaa fi maddoota isaa hojjettoota ramadamaniif qoodi", "join": "Turjumaana waliin wal qunnami", "leave": "Sagalee keessaa ba’i", "cancel": "Gaaffii turjumaanaa haqi", "none": "Dhaabbanni hirmaatu amma hin jiru.", "waiting": "Turjumaanni hanga fudhatutti eegi.", "agency": "Dhaabbata filadhu"]
      return labels[rawValue] ?? rawValue
    case .ar:
      let labels: [String: String] = ["title": "مترجم بشري", "request": "طلب مترجم", "share": "مشاركة هذه المحادثة ومصادرها مع الموظفين المكلفين", "join": "الاتصال بالمترجم", "leave": "مغادرة الصوت", "cancel": "إلغاء طلب المترجم", "none": "لا توجد جهة مشاركة مدرجة بعد.", "waiting": "بانتظار قبول مترجم.", "agency": "اختر الجهة"]
      return labels[rawValue] ?? rawValue
    case .es:
      let labels: [String: String] = ["title": "Intérprete humano", "request": "Solicitar intérprete", "share": "Compartir esta conversación y sus fuentes con el personal asignado", "join": "Conectar con intérprete", "leave": "Salir del audio", "cancel": "Cancelar solicitud", "none": "Aún no hay agencias participantes.", "waiting": "Esperando que un intérprete acepte.", "agency": "Elige agencia"]
      return labels[rawValue] ?? rawValue
    }
  }
}
