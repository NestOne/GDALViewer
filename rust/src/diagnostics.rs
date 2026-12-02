use crate::i18n::Language;

type Translations = [&'static str; 7];

const CAUSE_SEPARATOR: &str = ": ";
const NO_RASTER_BANDS: &str = "栅格没有可用的尺寸或波段";
const WORKER_ERROR: Translations = [
    "无法启动栅格读取线程",
    "Could not start the raster reader thread",
    "ラスター読み取りスレッドを起動できませんでした",
    "Impossible de démarrer le thread de lecture du raster",
    "Не удалось запустить поток чтения растра",
    "Não foi possível iniciar a thread de leitura do raster",
    "تعذّر بدء مؤشر ترابط قارئ البيانات النقطية",
];

pub fn localize(language: Language, raw: &str) -> String {
    let index = language.index();
    if index == 0 {
        return raw.to_owned();
    }

    // The worker places a path or its startup message on a separate line.
    if let Some((first, rest)) = raw.split_once('\n') {
        if first == WORKER_ERROR[0] {
            return format!("{}\n{rest}", WORKER_ERROR[index]);
        }
        if let Some(error) = translate_open_error(first, rest, index) {
            return format!("{first}\n{error}");
        }
    }
    let mut translated = String::with_capacity(raw.len());
    append_chain(&mut translated, raw, index);
    translated
}

fn translate_open_error(path: &str, error: &str, index: usize) -> Option<String> {
    for translations in PATH_CONTEXTS {
        let prefix = translations[0].strip_suffix("{}").unwrap();
        if let Some(rest) = error
            .strip_prefix(prefix)
            .and_then(|message| message.strip_prefix(path))
        {
            if rest.is_empty() {
                return Some(translations[index].replacen("{}", path, 1));
            }
            if let Some(cause) = rest.strip_prefix(CAUSE_SEPARATOR) {
                let mut result = translations[index].replacen("{}", path, 1);
                result.push_str(CAUSE_SEPARATOR);
                append_chain(&mut result, cause, index);
                return Some(result);
            }
        }
    }
    if capture(UNSUPPORTED_FORMAT[0], error) == Some(path) || error == NO_RASTER_BANDS {
        return translate_message(error, index);
    }
    None
}

fn append_chain(output: &mut String, mut raw: &str, index: usize) {
    // anyhow's alternate Display joins contexts with ": ". Once an unrecognized
    // cause is reached, retain it as a whole, including any separators within it.
    while let Some((context, cause)) = raw.split_once(CAUSE_SEPARATOR) {
        let Some(translated) = translate_message(context, index) else {
            break;
        };
        output.push_str(&translated);
        output.push_str(CAUSE_SEPARATOR);
        raw = cause;
    }
    match translate_message(raw, index) {
        Some(translated) => output.push_str(&translated),
        None => output.push_str(raw),
    }
}

fn translate_message(raw: &str, index: usize) -> Option<String> {
    if let Some(translation) = exact(raw, index) {
        return Some(translation.to_owned());
    }
    for translations in PATH_CONTEXTS.iter().chain(PARAMETERIZED) {
        if let Some(value) = capture(translations[0], raw) {
            return Some(translations[index].replacen("{}", value, 1));
        }
    }

    let (decoded, expected) = raw
        .strip_prefix("Imagine 压缩块解码像元数为 ")?
        .split_once("，应为 ")?;
    if !digits(decoded) || !digits(expected) {
        return None;
    }
    let (prefix, rest) = DECODED_PIXELS[index].split_once("{}").unwrap();
    let (middle, suffix) = rest.split_once("{}").unwrap();
    Some(format!("{prefix}{decoded}{middle}{expected}{suffix}"))
}

fn capture<'a>(template: &str, message: &'a str) -> Option<&'a str> {
    let (prefix, suffix) = template.split_once("{}")?;
    let value = message.strip_prefix(prefix)?.strip_suffix(suffix)?;
    (!value.is_empty()).then_some(value)
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

const PATH_CONTEXTS: &[Translations] = &[
    [
        "无法打开关联文件 {}",
        "Could not open companion file {}",
        "関連ファイル {} を開けませんでした",
        "Impossible d’ouvrir le fichier associé {}",
        "Не удалось открыть связанный файл {}",
        "Não foi possível abrir o arquivo associado {}",
        "تعذّر فتح الملف المرافق {}",
    ],
    [
        "无法打开 {}",
        "Could not open {}",
        "{} を開けませんでした",
        "Impossible d’ouvrir {}",
        "Не удалось открыть {}",
        "Não foi possível abrir {}",
        "تعذّر فتح {}",
    ],
    [
        "无法读取 ERDAS Imagine 文件 {}",
        "Could not read ERDAS Imagine file {}",
        "ERDAS Imagine ファイル {} を読み取れませんでした",
        "Impossible de lire le fichier ERDAS Imagine {}",
        "Не удалось прочитать файл ERDAS Imagine {}",
        "Não foi possível ler o arquivo ERDAS Imagine {}",
        "تعذّرت قراءة ملف ERDAS Imagine {}",
    ],
    [
        "无法读取 TIFF 文件 {}",
        "Could not read TIFF file {}",
        "TIFF ファイル {} を読み取れませんでした",
        "Impossible de lire le fichier TIFF {}",
        "Не удалось прочитать файл TIFF {}",
        "Não foi possível ler o arquivo TIFF {}",
        "تعذّرت قراءة ملف TIFF {}",
    ],
    [
        "无法读取 ENVI IMG 文件 {}",
        "Could not read ENVI IMG file {}",
        "ENVI IMG ファイル {} を読み取れませんでした",
        "Impossible de lire le fichier ENVI IMG {}",
        "Не удалось прочитать файл ENVI IMG {}",
        "Não foi possível ler o arquivo ENVI IMG {}",
        "تعذّرت قراءة ملف ENVI IMG {}",
    ],
    [
        "无法预览 {}",
        "Could not preview {}",
        "{} のプレビューを生成できませんでした",
        "Impossible de prévisualiser {}",
        "Не удалось создать предпросмотр {}",
        "Não foi possível gerar uma prévia de {}",
        "تعذّرت معاينة {}",
    ],
];

const UNSUPPORTED_FORMAT: Translations = [
    "无法识别 {}。支持 TIFF、ERDAS Imagine IMG 和带 ENVI 头文件的 IMG。",
    "Could not recognize {}. Supported formats are TIFF, ERDAS Imagine IMG, and IMG with an ENVI header.",
    "{} の形式を認識できませんでした。TIFF、ERDAS Imagine IMG、ENVI ヘッダー付き IMG に対応しています。",
    "Format de {} non reconnu. Les formats TIFF, ERDAS Imagine IMG et IMG avec un en-tête ENVI sont pris en charge.",
    "Не удалось распознать формат {}. Поддерживаются TIFF, ERDAS Imagine IMG и IMG с заголовком ENVI.",
    "Não foi possível reconhecer o formato de {}. São compatíveis os formatos TIFF, ERDAS Imagine IMG e IMG com cabeçalho ENVI.",
    "تعذّر التعرّف على تنسيق {}. التنسيقات المدعومة هي TIFF وERDAS Imagine IMG وIMG مع ترويسة ENVI.",
];

const PARAMETERIZED: &[Translations] = &[
    UNSUPPORTED_FORMAT,
    [
        "关联文件 {} 的文件头无效",
        "Companion file {} has an invalid header",
        "関連ファイル {} のヘッダーが無効です",
        "L’en-tête du fichier associé {} est invalide",
        "Недействительный заголовок связанного файла {}",
        "O cabeçalho do arquivo associado {} é inválido",
        "ترويسة الملف المرافق {} غير صالحة",
    ],
    [
        "金字塔条目不存在 ({})",
        "Overview entry not found ({})",
        "ピラミッドのエントリが見つかりません ({})",
        "Entrée de pyramide introuvable ({})",
        "Запись пирамиды не найдена ({})",
        "Entrada da pirâmide não encontrada ({})",
        "لم يُعثر على المدخلة في مستويات العرض الهرمية ({})",
    ],
    [
        "未知的 Imagine 像元类型 {}",
        "Unknown Imagine pixel type {}",
        "不明な Imagine ピクセル型 {}",
        "Type de pixel Imagine inconnu ({})",
        "Неизвестный тип пикселя Imagine ({})",
        "Tipo de pixel Imagine desconhecido ({})",
        "نوع بكسل Imagine غير معروف ({})",
    ],
    [
        "Imagine 的 {} 压缩像元无法预览",
        "Compressed Imagine pixels of type {} cannot be previewed",
        "Imagine の圧縮ピクセル型 {} はプレビューできません",
        "Impossible de prévisualiser les pixels Imagine compressés de type {}",
        "Предпросмотр сжатых пикселей Imagine типа {} недоступен",
        "Não é possível gerar uma prévia dos pixels compactados do Imagine do tipo {}",
        "تتعذّر معاينة بكسلات Imagine المضغوطة من النوع {}",
    ],
    [
        "未知的 Imagine 压缩位宽 {}",
        "Unknown Imagine compression bit width {}",
        "Imagine の圧縮ビット幅 {} は不明です",
        "Largeur en bits inconnue pour la compression Imagine ({})",
        "Неизвестная разрядность сжатия Imagine ({})",
        "Largura em bits desconhecida para a compressão Imagine ({})",
        "عرض البت غير معروف في ضغط Imagine ({})",
    ],
    [
        ".ovr 波段 {} 的类型与 IMG 不一致",
        "The data type of .ovr band {} does not match IMG",
        ".ovr のバンド {} のデータ型が IMG と一致しません",
        "Le type de la bande {} du fichier .ovr ne correspond pas à celui du fichier IMG",
        "Тип данных канала {} в файле .ovr не совпадает с типом в IMG",
        "O tipo de dados da banda {} do arquivo .ovr difere do tipo no IMG",
        "نوع بيانات النطاق {} في ملف .ovr غير مطابق لنوعه في IMG",
    ],
    [
        ".ovr 尺寸 {} 与 IMG 金字塔网格不匹配",
        ".ovr dimensions {} do not match the IMG overview grid",
        ".ovr のサイズ {} が IMG のピラミッドグリッドと一致しません",
        "Les dimensions {} du fichier .ovr ne correspondent pas à la grille de la pyramide IMG",
        "Размеры файла .ovr ({}) не соответствуют сетке пирамиды IMG",
        "As dimensões {} do arquivo .ovr não correspondem à grade da pirâmide de IMG",
        "أبعاد ملف .ovr ({}) غير مطابقة لشبكة مستويات العرض الهرمية لملف IMG",
    ],
];

const DECODED_PIXELS: Translations = [
    "Imagine 压缩块解码像元数为 {}，应为 {}",
    "The compressed Imagine block decoded to {} pixels, expected {}",
    "圧縮された Imagine ブロックの復号結果は {} ピクセルです。期待値は {} ピクセルです",
    "Le décodage du bloc Imagine compressé a produit {} pixels au lieu de {}",
    "Из сжатого блока Imagine декодировано {} пикселей, ожидалось {}",
    "O bloco compactado do Imagine produziu {} pixels após a decodificação. Eram esperados {}",
    "نتج عن فك ترميز كتلة Imagine المضغوطة {} بكسل، والمتوقع {}",
];

fn exact(raw: &str, index: usize) -> Option<&'static str> {
    let translations = match raw {
        // Worker operations
        "读取当前可见范围失败" => [
            "Failed to read the visible raster area",
            "表示中のラスター範囲を読み取れませんでした",
            "Impossible de lire la zone visible du raster",
            "Не удалось прочитать видимую область растра",
            "Não foi possível ler a área visível do raster",
            "تعذّرت قراءة المنطقة الظاهرة من البيانات النقطية",
        ],
        "读取显示范围的统计样本失败" => [
            "Failed to read samples for the display range",
            "表示範囲の計算用サンプルを読み取れませんでした",
            "Impossible de lire les échantillons nécessaires à la plage d’affichage",
            "Не удалось прочитать выборку для расчёта диапазона отображения",
            "Não foi possível ler as amostras para o intervalo de visualização",
            "تعذّرت قراءة العينات اللازمة لحساب نطاق العرض",
        ],
        "计算波段显示范围失败" => [
            "Failed to calculate the band display range",
            "バンドの表示範囲を計算できませんでした",
            "Impossible de calculer la plage d’affichage de la bande",
            "Не удалось вычислить диапазон отображения канала",
            "Não foi possível calcular o intervalo de visualização da banda",
            "تعذّر حساب نطاق قيم العرض للنطاق",
        ],
        "生成栅格颜色失败" => [
            "Failed to generate raster colors",
            "ラスターの色を生成できませんでした",
            "Impossible de générer les couleurs du raster",
            "Не удалось вычислить цвета растра",
            "Não foi possível gerar as cores do raster",
            "تعذّر إنشاء ألوان البيانات النقطية",
        ],
        "测速时重新打开文件失败" => [
            "Failed to reopen the file during the benchmark",
            "速度測定時にファイルを開き直せませんでした",
            "Impossible de rouvrir le fichier pendant le test de vitesse",
            "Не удалось повторно открыть файл при проверке скорости",
            "Não foi possível reabrir o arquivo durante o teste de velocidade",
            "تعذّرت إعادة فتح الملف أثناء اختبار السرعة",
        ],
        "测速时读取左上角区域失败" => [
            "Failed to read the upper-left area during the benchmark",
            "速度測定時に左上の範囲を読み取れませんでした",
            "Impossible de lire la zone supérieure gauche pendant le test de vitesse",
            "Не удалось прочитать верхнюю левую область при проверке скорости",
            "Não foi possível ler a área superior esquerda durante o teste de velocidade",
            "تعذّرت قراءة المنطقة العلوية اليسرى أثناء اختبار السرعة",
        ],
        "测速时计算波段显示范围失败" => [
            "Failed to calculate the band display range during the benchmark",
            "速度測定時にバンドの表示範囲を計算できませんでした",
            "Impossible de calculer la plage d’affichage de la bande pendant le test de vitesse",
            "Не удалось вычислить диапазон отображения канала при проверке скорости",
            "Não foi possível calcular o intervalo de visualização da banda durante o teste de velocidade",
            "تعذّر حساب نطاق قيم العرض للنطاق أثناء اختبار السرعة",
        ],
        // Raster opening and previews
        NO_RASTER_BANDS => [
            "Raster has no usable dimensions or bands",
            "ラスターに有効なサイズまたはバンドがありません",
            "Le raster n’a pas de dimensions ou de bandes utilisables",
            "У растра нет допустимых размеров или доступных каналов",
            "O raster não tem dimensões ou bandas utilizáveis",
            "البيانات النقطية تفتقر إلى أبعاد أو نطاقات صالحة",
        ],
        "文件大于 1 GiB 且没有金字塔，仅可查看元数据" => [
            "The file exceeds 1 GiB and has no overviews, so only metadata is available",
            "ファイルが 1 GiB を超え、ピラミッドがないため、メタデータのみ表示できます",
            "Le fichier dépasse 1 GiB et ne contient pas de pyramide. Seules les métadonnées sont disponibles",
            "Размер файла превышает 1 GiB и пирамида отсутствует. Доступны только метаданные",
            "O arquivo excede 1 GiB e não tem pirâmides. Apenas os metadados estão disponíveis",
            "يتجاوز حجم الملف 1 GiB ولا يحتوي على مستويات عرض هرمية. البيانات الوصفية وحدها متاحة",
        ],
        "读取范围超出栅格尺寸" => [
            "The requested window is outside the raster bounds",
            "読み取りウィンドウがラスターの範囲を超えています",
            "La fenêtre demandée dépasse les limites du raster",
            "Запрошенное окно выходит за границы растра",
            "A janela de leitura solicitada está fora dos limites do raster",
            "تتجاوز نافذة القراءة المطلوبة حدود البيانات النقطية",
        ],
        "预览的宽度和高度必须大于零" => [
            "Preview width and height must be greater than zero",
            "プレビューの幅と高さは 0 より大きい必要があります",
            "La largeur et la hauteur de l’aperçu doivent être supérieures à zéro",
            "Ширина и высота предпросмотра должны быть больше нуля",
            "A largura e a altura da prévia devem ser maiores que zero",
            "يجب أن يكون عرض المعاينة وارتفاعها أكبر من الصفر",
        ],
        "请求中没有有效的波段序号" => [
            "The request contains no valid band indices",
            "リクエストに有効なバンド番号が含まれていません",
            "La requête ne contient aucun indice de bande valide",
            "В запросе нет допустимых номеров каналов",
            "A solicitação não contém índices de banda válidos",
            "لا يتضمّن الطلب أي فهارس نطاقات صالحة",
        ],
        "预览尺寸过大" => [
            "Preview dimensions are too large",
            "プレビューのサイズが大きすぎます",
            "Les dimensions de l’aperçu sont trop grandes",
            "Слишком большие размеры предпросмотра",
            "As dimensões da prévia são muito grandes",
            "أبعاد المعاينة كبيرة جدًا",
        ],
        "金字塔有效性掩膜尺寸不一致" => [
            "Overview validity mask size does not match",
            "ピラミッドの有効性マスクのサイズが一致しません",
            "La taille du masque de validité de la pyramide ne correspond pas",
            "Размер маски допустимых пикселей пирамиды не совпадает",
            "O tamanho da máscara de validade da pirâmide não coincide",
            "حجم قناع الصلاحية لمستوى العرض الهرمي غير مطابق",
        ],
        "预览内存不足" => [
            "Not enough memory for the preview",
            "プレビューに必要なメモリが不足しています",
            "Mémoire insuffisante pour l’aperçu",
            "Недостаточно памяти для предпросмотра",
            "Memória insuficiente para a prévia",
            "الذاكرة غير كافية للمعاينة",
        ],
        "RGBA 图像尺寸过大" => [
            "RGBA image dimensions are too large",
            "RGBA 画像のサイズが大きすぎます",
            "Les dimensions de l’image RGBA sont trop grandes",
            "Слишком большие размеры изображения RGBA",
            "As dimensões da imagem RGBA são muito grandes",
            "أبعاد صورة RGBA كبيرة جدًا",
        ],
        "无法分配 RGBA 图像内存" => [
            "Could not allocate memory for the RGBA image",
            "RGBA 画像用のメモリを確保できませんでした",
            "Impossible d’allouer de la mémoire à l’image RGBA",
            "Не удалось выделить память для изображения RGBA",
            "Não foi possível reservar memória para a imagem RGBA",
            "تعذّر تخصيص ذاكرة لصورة RGBA",
        ],
        "栅格窗口尺寸过大" => [
            "Raster window dimensions are too large",
            "ラスターウィンドウのサイズが大きすぎます",
            "Les dimensions de la fenêtre du raster sont trop grandes",
            "Слишком большие размеры окна растра",
            "As dimensões da janela do raster são muito grandes",
            "أبعاد نافذة البيانات النقطية كبيرة جدًا",
        ],
        "读取的波段数量与显示配置不一致" => [
            "The number of bands read does not match the display settings",
            "読み取ったバンド数が表示設定と一致しません",
            "Le nombre de bandes lues ne correspond pas aux paramètres d’affichage",
            "Число прочитанных каналов не соответствует настройкам отображения",
            "O número de bandas lidas não corresponde às configurações de exibição",
            "عدد النطاقات المقروءة غير مطابق لإعدادات العرض",
        ],
        "波段长度与栅格窗口尺寸不一致" => [
            "Band length does not match the raster window dimensions",
            "バンドのデータ長がラスターウィンドウのサイズと一致しません",
            "La longueur de la bande ne correspond pas aux dimensions de la fenêtre du raster",
            "Длина канала не соответствует размерам окна растра",
            "O comprimento da banda não corresponde às dimensões da janela do raster",
            "طول النطاق غير مطابق لأبعاد نافذة البيانات النقطية",
        ],
        // TIFF, ENVI, and external overviews
        "文件路径无法表示为 UTF-8" => [
            "The file path cannot be represented as UTF-8",
            "ファイルパスを UTF-8 で表現できません",
            "Le chemin du fichier ne peut pas être représenté en UTF-8",
            "Путь к файлу невозможно представить в UTF-8",
            "O caminho do arquivo não pode ser representado em UTF-8",
            "يتعذّر تمثيل مسار الملف بترميز UTF-8",
        ],
        "无有效 TIFF 图像目录" => [
            "No valid TIFF image directory",
            "有効な TIFF 画像ディレクトリがありません",
            "Aucun répertoire d’image TIFF valide",
            "Нет допустимого каталога изображений TIFF",
            "Não existe um diretório de imagem TIFF válido",
            "لا يوجد دليل صور TIFF صالح",
        ],
        "无法读取 ENVI 头文件" => [
            "Could not read the ENVI header file",
            "ENVI ヘッダーファイルを読み取れませんでした",
            "Impossible de lire le fichier d’en-tête ENVI",
            "Не удалось прочитать файл заголовка ENVI",
            "Não foi possível ler o arquivo de cabeçalho ENVI",
            "تعذّرت قراءة ملف ترويسة ENVI",
        ],
        "文件头与可用的栅格驱动不匹配" => [
            "The file header does not match any available raster driver",
            "ファイルヘッダーが利用可能なラスター形式と一致しません",
            "L’en-tête du fichier ne correspond à aucun pilote raster disponible",
            "Заголовок файла не соответствует ни одному доступному драйверу растра",
            "O cabeçalho do arquivo não corresponde a nenhum driver raster disponível",
            "ترويسة الملف غير مطابقة لأي برنامج تشغيل متاح للبيانات النقطية",
        ],
        "当前栅格驱动无法按窗口打开文件" => [
            "This raster driver cannot open the file for windowed reads",
            "このラスター形式ではファイルをウィンドウ単位で読み取れません",
            "Ce pilote raster ne peut pas ouvrir le fichier pour une lecture par fenêtres",
            "Этот драйвер растра не поддерживает чтение файла по окнам",
            "Este driver raster não pode abrir o arquivo para leitura por janelas",
            "برنامج تشغيل البيانات النقطية هذا لا يدعم فتح الملف للقراءة بالنوافذ",
        ],
        "金字塔路径无法表示为 UTF-8" => [
            "The overview path cannot be represented as UTF-8",
            "ピラミッドのパスを UTF-8 で表現できません",
            "Le chemin de la pyramide ne peut pas être représenté en UTF-8",
            "Путь к пирамиде невозможно представить в UTF-8",
            "O caminho da pirâmide não pode ser representado em UTF-8",
            "يتعذّر تمثيل مسار ملف مستويات العرض الهرمية بترميز UTF-8",
        ],
        ".ovr 文件不是有效的 TIFF 金字塔" => [
            "The .ovr file is not a valid TIFF overview",
            ".ovr ファイルは有効な TIFF ピラミッドではありません",
            "Le fichier .ovr ne contient pas de pyramide TIFF valide",
            "Файл .ovr не является допустимой пирамидой TIFF",
            "O arquivo .ovr não contém uma pirâmide TIFF válida",
            "ملف .ovr لا يحتوي على مستويات عرض هرمية صالحة بتنسيق TIFF",
        ],
        ".ovr 波段数量与 IMG 不一致" => [
            "The number of bands in .ovr does not match IMG",
            ".ovr のバンド数が IMG と一致しません",
            "Le nombre de bandes du fichier .ovr diffère de celui du fichier IMG",
            "Число каналов в файле .ovr не совпадает с числом каналов в IMG",
            "O número de bandas do arquivo .ovr difere do número de bandas do IMG",
            "عدد النطاقات في ملف .ovr غير مطابق لعددها في IMG",
        ],
        "解码输出与请求尺寸不一致" => [
            "Decoded output does not match the requested dimensions",
            "復号結果のサイズが要求されたサイズと一致しません",
            "Les données décodées ne correspondent pas aux dimensions demandées",
            "Размеры декодированных данных не соответствуют запрошенным",
            "Os dados decodificados não correspondem às dimensões solicitadas",
            "أبعاد البيانات بعد فك الترميز غير مطابقة للأبعاد المطلوبة",
        ],
        // Supplemental metadata
        "PAM 元数据超过 32 MiB" => [
            "PAM metadata exceeds 32 MiB",
            "PAM メタデータが 32 MiB を超えています",
            "Les métadonnées PAM dépassent 32 MiB",
            "Объём метаданных PAM превышает 32 MiB",
            "Os metadados PAM excedem 32 MiB",
            "حجم البيانات الوصفية لـ PAM يتجاوز 32 MiB",
        ],
        "XML 元数据结构过深" => [
            "XML metadata is nested too deeply",
            "XML メタデータの入れ子が深すぎます",
            "Les métadonnées XML contiennent trop de niveaux imbriqués",
            "Слишком большая глубина вложенности метаданных XML",
            "Os metadados XML têm muitos níveis de aninhamento",
            "بنية البيانات الوصفية بصيغة XML متداخلة بعمق مفرط",
        ],
        "XML 元数据缺少根节点" => [
            "XML metadata is missing its root element",
            "XML メタデータにルート要素がありません",
            "L’élément racine des métadonnées XML est manquant",
            "В метаданных XML отсутствует корневой элемент",
            "Falta o elemento raiz nos metadados XML",
            "عنصر الجذر مفقود في البيانات الوصفية بصيغة XML",
        ],
        "XML 元数据缺少结束节点" => [
            "XML metadata is missing a closing element",
            "XML メタデータに終了タグがありません",
            "Une balise fermante manque dans les métadonnées XML",
            "В метаданных XML отсутствует закрывающий тег",
            "Falta uma tag de fechamento nos metadados XML",
            "وسم الإغلاق مفقود في البيانات الوصفية بصيغة XML",
        ],
        "XML 元数据未完整闭合" => [
            "XML metadata has unclosed elements",
            "XML メタデータに閉じられていない要素があります",
            "Les métadonnées XML contiennent des éléments non fermés",
            "В метаданных XML есть незакрытые элементы",
            "Os metadados XML contêm elementos sem fechamento",
            "تحتوي البيانات الوصفية بصيغة XML على عناصر غير مغلقة",
        ],
        // ERDAS Imagine
        "Imagine 记录超出文件范围" => [
            "The Imagine record extends beyond the end of the file",
            "Imagine レコードがファイルの範囲を超えています",
            "L’enregistrement Imagine dépasse la fin du fichier",
            "Запись Imagine выходит за пределы файла",
            "O registro do Imagine ultrapassa o fim do arquivo",
            "يتجاوز سجل Imagine نهاية الملف",
        ],
        "关联文件没有 EHFA 文件头" => [
            "The companion file has no EHFA header",
            "関連ファイルに EHFA ヘッダーがありません",
            "Le fichier associé ne contient pas d’en-tête EHFA",
            "В связанном файле отсутствует заголовок EHFA",
            "O arquivo associado não tem cabeçalho EHFA",
            "لا يحتوي الملف المرافق على ترويسة EHFA",
        ],
        "Imagine 文件头缺少地址" => [
            "The Imagine header is missing an offset",
            "Imagine のヘッダーにオフセットがありません",
            "Un décalage est manquant dans l’en-tête Imagine",
            "В заголовке Imagine отсутствует смещение",
            "Falta um deslocamento no cabeçalho do Imagine",
            "إزاحة مفقودة في ترويسة Imagine",
        ],
        "Imagine 缺少根目录" => [
            "The Imagine root directory is missing",
            "Imagine のルートディレクトリがありません",
            "Le répertoire racine Imagine est manquant",
            "Отсутствует корневой каталог Imagine",
            "O diretório raiz do Imagine está ausente",
            "الدليل الجذري لـ Imagine مفقود",
        ],
        "Imagine 节点链包含循环" => [
            "The Imagine node chain contains a cycle",
            "Imagine のノードチェーンが循環しています",
            "La chaîne de nœuds Imagine contient un cycle",
            "Цепочка узлов Imagine содержит цикл",
            "A cadeia de nós do Imagine contém um ciclo",
            "تحتوي سلسلة عقد Imagine على حلقة",
        ],
        "Imagine 元数据节点过大" => [
            "The Imagine metadata node is too large",
            "Imagine のメタデータノードが大きすぎます",
            "Le nœud de métadonnées Imagine est trop volumineux",
            "Узел метаданных Imagine слишком велик",
            "O nó de metadados do Imagine é grande demais",
            "حجم عقدة البيانات الوصفية في Imagine كبير جدًا",
        ],
        "Imagine 波段的栅格尺寸不一致" => [
            "Imagine bands have inconsistent raster dimensions",
            "Imagine のバンド間でラスターのサイズが一致しません",
            "Les dimensions raster diffèrent entre les bandes Imagine",
            "Размеры растра различаются между каналами Imagine",
            "As dimensões do raster variam entre as bandas do Imagine",
            "تختلف أبعاد البيانات النقطية بين نطاقات Imagine",
        ],
        "Imagine 文件没有可用的波段" => [
            "The Imagine file has no usable bands",
            "Imagine ファイルに利用可能なバンドがありません",
            "Le fichier Imagine ne contient aucune bande utilisable",
            "В файле Imagine нет доступных каналов",
            "O arquivo do Imagine não tem bandas utilizáveis",
            "لا يحتوي ملف Imagine على نطاقات صالحة للاستخدام",
        ],
        "Imagine 波段头不完整" => [
            "The Imagine band header is incomplete",
            "Imagine のバンドヘッダーが不完全です",
            "L’en-tête de bande Imagine est incomplet",
            "Заголовок канала Imagine неполный",
            "O cabeçalho da banda do Imagine está incompleto",
            "ترويسة النطاق في Imagine غير مكتملة",
        ],
        "Imagine 的栅格尺寸或块尺寸为零" => [
            "The Imagine raster or block has a zero dimension",
            "Imagine のラスターまたはブロックのサイズが 0 です",
            "Le raster ou le bloc Imagine a une dimension nulle",
            "Один из размеров растра или блока Imagine равен нулю",
            "O raster ou o bloco do Imagine tem uma dimensão igual a zero",
            "أحد أبعاد البيانات النقطية أو الكتلة في Imagine يساوي صفرًا",
        ],
        "Imagine 波段头缺少数据类型" => [
            "The Imagine band header is missing its data type",
            "Imagine のバンドヘッダーにデータ型がありません",
            "Le type de données manque dans l’en-tête de bande Imagine",
            "В заголовке канала Imagine отсутствует тип данных",
            "O tipo de dados está ausente no cabeçalho da banda do Imagine",
            "نوع البيانات مفقود في ترويسة النطاق في Imagine",
        ],
        "Imagine 块索引头不完整" => [
            "The Imagine block index header is incomplete",
            "Imagine のブロックインデックスヘッダーが不完全です",
            "L’en-tête de l’index des blocs Imagine est incomplet",
            "Заголовок индекса блоков Imagine неполный",
            "O cabeçalho do índice de blocos do Imagine está incompleto",
            "ترويسة فهرس الكتل في Imagine غير مكتملة",
        ],
        "Imagine 块索引超出大小限制" => [
            "The Imagine block index exceeds the size limit",
            "Imagine のブロックインデックスがサイズの上限を超えています",
            "L’index des blocs Imagine dépasse la taille maximale",
            "Индекс блоков Imagine превышает допустимый размер",
            "O índice de blocos do Imagine excede o limite de tamanho",
            "يتجاوز فهرس الكتل في Imagine الحد الأقصى للحجم",
        ],
        "Imagine 块索引记录不完整" => [
            "The Imagine block index entry is incomplete",
            "Imagine のブロックインデックスのエントリが不完全です",
            "L’entrée de l’index des blocs Imagine est incomplète",
            "Запись индекса блоков Imagine неполная",
            "A entrada do índice de blocos do Imagine está incompleta",
            "مدخلة فهرس الكتل في Imagine غير مكتملة",
        ],
        "Imagine 波段没有可读取的块索引" => [
            "The Imagine band has no readable block index",
            "Imagine のバンドに読み取り可能なブロックインデックスがありません",
            "La bande Imagine ne contient aucun index de blocs lisible",
            "У канала Imagine нет доступного для чтения индекса блоков",
            "A banda do Imagine não tem um índice de blocos legível",
            "لا يحتوي نطاق Imagine على فهرس كتل قابل للقراءة",
        ],
        "Imagine 溢出文件名称不完整" => [
            "The Imagine spill file name is incomplete",
            "Imagine のスピルファイル名が不完全です",
            "Le nom du fichier de débordement Imagine est incomplet",
            "Имя внешнего файла данных Imagine неполное",
            "O nome do arquivo externo do Imagine está incompleto",
            "اسم ملف Imagine الخارجي غير مكتمل",
        ],
        "Imagine 溢出文件掩膜地址无效" => [
            "The Imagine spill file has an invalid mask offset",
            "Imagine のスピルファイルのマスクオフセットが無効です",
            "Le décalage du masque dans le fichier de débordement Imagine est invalide",
            "Недопустимое смещение маски во внешнем файле данных Imagine",
            "O deslocamento da máscara no arquivo externo do Imagine é inválido",
            "إزاحة القناع في ملف Imagine الخارجي غير صالحة",
        ],
        "Imagine 溢出文件缺少数据地址" => [
            "The Imagine spill file is missing its data offset",
            "Imagine のスピルファイルにデータのオフセットがありません",
            "Le décalage des données manque dans le fichier de débordement Imagine",
            "Во внешнем файле данных Imagine отсутствует смещение данных",
            "Falta o deslocamento dos dados no arquivo externo do Imagine",
            "إزاحة البيانات مفقودة في ملف Imagine الخارجي",
        ],
        "Imagine 溢出文件缺少波段数" => [
            "The Imagine spill file is missing its band count",
            "Imagine のスピルファイルにバンド数がありません",
            "Le nombre de bandes manque dans le fichier de débordement Imagine",
            "Во внешнем файле данных Imagine отсутствует число каналов",
            "Falta a contagem de bandas no arquivo externo do Imagine",
            "عدد النطاقات مفقود في ملف Imagine الخارجي",
        ],
        "Imagine 溢出文件缺少波段序号" => [
            "The Imagine spill file is missing its band index",
            "Imagine のスピルファイルにバンド番号がありません",
            "L’indice de bande manque dans le fichier de débordement Imagine",
            "Во внешнем файле данных Imagine отсутствует номер канала",
            "Falta o índice da banda no arquivo externo do Imagine",
            "فهرس النطاق مفقود في ملف Imagine الخارجي",
        ],
        "Imagine 溢出文件波段序号无效" => [
            "The Imagine spill file has an invalid band index",
            "Imagine のスピルファイルのバンド番号が無効です",
            "L’indice de bande dans le fichier de débordement Imagine est invalide",
            "Недопустимый номер канала во внешнем файле данных Imagine",
            "O índice da banda no arquivo externo do Imagine é inválido",
            "فهرس النطاق في ملف Imagine الخارجي غير صالح",
        ],
        "Imagine 溢出文件的块索引或数据地址超出文件范围" => [
            "The Imagine spill file’s block index or data offset is outside the file bounds",
            "Imagine のスピルファイルのブロックインデックスまたはデータオフセットがファイルの範囲外です",
            "L’index des blocs ou le décalage des données dépasse les limites du fichier de débordement Imagine",
            "Индекс блоков или смещение данных выходит за пределы внешнего файла данных Imagine",
            "O índice de blocos ou o deslocamento dos dados está fora dos limites do arquivo externo do Imagine",
            "فهرس الكتل أو إزاحة البيانات خارج حدود ملف Imagine الخارجي",
        ],
        "Imagine 关联文件名称无效" => [
            "The Imagine companion file name is invalid",
            "Imagine の関連ファイル名が無効です",
            "Le nom du fichier associé Imagine est invalide",
            "Недопустимое имя связанного файла Imagine",
            "O nome do arquivo associado do Imagine é inválido",
            "اسم ملف Imagine المرافق غير صالح",
        ],
        "Imagine 块缺少样本" => [
            "The Imagine block is missing a sample",
            "Imagine のブロックにサンプルがありません",
            "Un échantillon manque dans le bloc Imagine",
            "В блоке Imagine отсутствует отсчёт",
            "Falta uma amostra no bloco do Imagine",
            "عينة مفقودة في كتلة Imagine",
        ],
        "Imagine 块尺寸超出大小限制" => [
            "Imagine block dimensions exceed the size limit",
            "Imagine のブロックのサイズが上限を超えています",
            "Les dimensions du bloc Imagine dépassent la limite autorisée",
            "Размеры блока Imagine превышают допустимые",
            "As dimensões do bloco do Imagine excedem o limite permitido",
            "تتجاوز أبعاد كتلة Imagine الحد المسموح به",
        ],
        "Imagine 溢出文件块地址无效" => [
            "The Imagine spill file has an invalid block offset",
            "Imagine のスピルファイルのブロックオフセットが無効です",
            "Le décalage du bloc dans le fichier de débordement Imagine est invalide",
            "Недопустимое смещение блока во внешнем файле данных Imagine",
            "O deslocamento do bloco no arquivo externo do Imagine é inválido",
            "إزاحة الكتلة في ملف Imagine الخارجي غير صالحة",
        ],
        "Imagine 块超过 256 MiB" => [
            "The Imagine block exceeds 256 MiB",
            "Imagine のブロックが 256 MiB を超えています",
            "Le bloc Imagine dépasse 256 MiB",
            "Размер блока Imagine превышает 256 MiB",
            "O bloco do Imagine excede 256 MiB",
            "يتجاوز حجم كتلة Imagine مقدار 256 MiB",
        ],
        "Imagine 无压缩块的样本不完整" => [
            "Samples in the uncompressed Imagine block are incomplete",
            "Imagine の非圧縮ブロックにサンプルが不足しています",
            "Les échantillons du bloc Imagine non compressé sont incomplets",
            "В несжатом блоке Imagine не хватает отсчётов",
            "As amostras no bloco não compactado do Imagine estão incompletas",
            "عينات كتلة Imagine غير المضغوطة غير مكتملة",
        ],
        "Imagine 块内存不足" => [
            "Not enough memory for the Imagine block",
            "Imagine のブロックに必要なメモリが不足しています",
            "Mémoire insuffisante pour le bloc Imagine",
            "Недостаточно памяти для блока Imagine",
            "Memória insuficiente para o bloco do Imagine",
            "الذاكرة غير كافية لكتلة Imagine",
        ],
        "Imagine 金字塔算法字段不完整" => [
            "The Imagine overview algorithm field is incomplete",
            "Imagine のピラミッドアルゴリズムのフィールドが不完全です",
            "Le champ de l’algorithme de pyramide Imagine est incomplet",
            "Поле алгоритма построения пирамиды Imagine неполное",
            "O campo do algoritmo da pirâmide do Imagine está incompleto",
            "حقل خوارزمية مستويات العرض الهرمية في Imagine غير مكتمل",
        ],
        "Imagine 金字塔缺少条目数" => [
            "The Imagine overview is missing its entry count",
            "Imagine のピラミッドにエントリ数がありません",
            "Le nombre d’entrées manque dans la pyramide Imagine",
            "В пирамиде Imagine отсутствует число записей",
            "Falta a contagem de entradas na pirâmide do Imagine",
            "عدد المدخلات مفقود في مستويات العرض الهرمية في Imagine",
        ],
        "Imagine 金字塔名称不完整" => [
            "The Imagine overview name is incomplete",
            "Imagine のピラミッド名が不完全です",
            "Le nom de la pyramide Imagine est incomplet",
            "Имя пирамиды Imagine неполное",
            "O nome da pirâmide do Imagine está incompleto",
            "اسم مستوى العرض الهرمي في Imagine غير مكتمل",
        ],
        "Imagine 色表条目数无效" => [
            "The Imagine color table has an invalid entry count",
            "Imagine のカラーテーブルのエントリ数が無効です",
            "Le nombre d’entrées de la table de couleurs Imagine est invalide",
            "Недопустимое число записей в таблице цветов Imagine",
            "O número de entradas na tabela de cores do Imagine é inválido",
            "عدد المدخلات في جدول ألوان Imagine غير صالح",
        ],
        "Imagine 色表列的类型或条目数无效" => [
            "An Imagine color table column has an invalid type or entry count",
            "Imagine のカラーテーブルの列の型またはエントリ数が無効です",
            "Le type ou le nombre d’entrées d’une colonne de la table de couleurs Imagine est invalide",
            "Недопустимый тип или число записей в столбце таблицы цветов Imagine",
            "Uma coluna da tabela de cores do Imagine tem um tipo ou número de entradas inválido",
            "نوع أحد أعمدة جدول ألوان Imagine أو عدد مدخلاته غير صالح",
        ],
        "Imagine 压缩块头不完整" => [
            "The compressed Imagine block header is incomplete",
            "Imagine の圧縮ブロックのヘッダーが不完全です",
            "L’en-tête du bloc Imagine compressé est incomplet",
            "Заголовок сжатого блока Imagine неполный",
            "O cabeçalho do bloco compactado do Imagine está incompleto",
            "ترويسة كتلة Imagine المضغوطة غير مكتملة",
        ],
        "Imagine 压缩块解码后超过 256 MiB" => [
            "The decoded Imagine block exceeds 256 MiB",
            "復号した Imagine のブロックが 256 MiB を超えています",
            "Le bloc Imagine décodé dépasse 256 MiB",
            "Размер блока Imagine после декодирования превышает 256 MiB",
            "O bloco do Imagine excede 256 MiB após a decodificação",
            "يتجاوز حجم كتلة Imagine بعد فك الترميز مقدار 256 MiB",
        ],
        "Imagine 压缩块内存不足" => [
            "Not enough memory for the compressed Imagine block",
            "Imagine の圧縮ブロックに必要なメモリが不足しています",
            "Mémoire insuffisante pour le bloc Imagine compressé",
            "Недостаточно памяти для сжатого блока Imagine",
            "Memória insuficiente para o bloco compactado do Imagine",
            "الذاكرة غير كافية لكتلة Imagine المضغوطة",
        ],
        "Imagine 压缩块的样本不完整" => [
            "Samples in the compressed Imagine block are incomplete",
            "Imagine の圧縮ブロックにサンプルが不足しています",
            "Les échantillons du bloc Imagine compressé sont incomplets",
            "В сжатом блоке Imagine не хватает отсчётов",
            "As amostras no bloco compactado do Imagine estão incompletas",
            "عينات كتلة Imagine المضغوطة غير مكتملة",
        ],
        "Imagine 压缩块的运行长度无效" => [
            "The compressed Imagine block has an invalid run length",
            "Imagine の圧縮ブロックのラン長が無効です",
            "La longueur d’une séquence dans le bloc Imagine compressé est invalide",
            "Недопустимая длина серии в сжатом блоке Imagine",
            "O comprimento de uma sequência no bloco compactado do Imagine é inválido",
            "طول تتابع القيم في كتلة Imagine المضغوطة غير صالح",
        ],
        "Imagine 压缩块缺少重复次数" => [
            "The compressed Imagine block is missing a repeat count",
            "Imagine の圧縮ブロックに繰り返し回数がありません",
            "Un nombre de répétitions manque dans le bloc Imagine compressé",
            "В сжатом блоке Imagine отсутствует счётчик повторов",
            "Falta uma contagem de repetições no bloco compactado do Imagine",
            "عدد التكرارات مفقود في كتلة Imagine المضغوطة",
        ],
        "Imagine 压缩块的重复次数不完整" => [
            "The repeat count in the compressed Imagine block is incomplete",
            "Imagine の圧縮ブロックの繰り返し回数が不完全です",
            "Le nombre de répétitions dans le bloc Imagine compressé est incomplet",
            "Неполный счётчик повторов в сжатом блоке Imagine",
            "A contagem de repetições no bloco compactado do Imagine está incompleta",
            "عدد التكرارات في كتلة Imagine المضغوطة غير مكتمل",
        ],
        _ => return None,
    };
    Some(translations[index - 1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context, anyhow};

    #[test]
    fn localizes_all_app_contexts_in_an_open_error() {
        let path = r"E:\无法预览 示例.TIF";
        let error = Err::<(), _>(anyhow!("无有效 TIFF 图像目录"))
            .with_context(|| format!("无法读取 TIFF 文件 {path}"))
            .unwrap_err();
        let raw = format!("{path}\n{error:#}");
        let translated = localize(Language::English, &raw);
        assert!(translated.starts_with(&format!("{path}\n")), "{translated}");
        assert!(translated.contains("TIFF image directory"), "{translated}");
        assert!(
            translated.contains(&format!("TIFF file {path}")),
            "{translated}"
        );
        assert_eq!(localize(Language::Chinese, &raw), raw);
    }

    #[test]
    fn preserves_unrecognized_causes_with_embedded_diagnostic_words() {
        let detail = "decoder failure: 无有效 TIFF 图像目录\nGDAL_METADATA: PIXELTYPE=SIGNEDBYTE";
        let error = Err::<(), _>(anyhow!(detail))
            .context("读取当前可见范围失败")
            .unwrap_err();
        let translated = localize(Language::English, &format!("{error:#}"));
        assert!(translated.starts_with("Failed to read"), "{translated}");
        assert!(translated.ends_with(detail), "{translated}");
        assert_eq!(localize(Language::French, detail), detail);
    }

    #[test]
    fn preserves_numbers_in_parameterized_diagnostics() {
        let raw = "Imagine 压缩块解码像元数为 13，应为 45";
        for lang in [
            Language::English,
            Language::Japanese,
            Language::French,
            Language::Russian,
            Language::Portuguese,
            Language::Arabic,
        ] {
            let translated = localize(lang, raw);
            assert_ne!(translated, raw);
            assert!(translated.contains("13") && translated.contains("45"));
        }
    }
}
