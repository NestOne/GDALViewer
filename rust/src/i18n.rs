#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Language {
    #[default]
    Chinese,
    English,
    Japanese,
    French,
    Russian,
    Portuguese,
    Arabic,
}

impl Language {
    pub const ALL: [Self; 7] = [
        Self::Chinese,
        Self::English,
        Self::Japanese,
        Self::French,
        Self::Russian,
        Self::Portuguese,
        Self::Arabic,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Chinese => "zh-CN",
            Self::English => "en",
            Self::Japanese => "ja",
            Self::French => "fr",
            Self::Russian => "ru",
            Self::Portuguese => "pt",
            Self::Arabic => "ar",
        }
    }

    pub fn from_code(input: &str) -> Option<Self> {
        if ["zh", "zh-Hans"]
            .iter()
            .any(|code| input.eq_ignore_ascii_case(code))
        {
            return Some(Self::Chinese);
        }
        Self::ALL
            .into_iter()
            .find(|language| input.eq_ignore_ascii_case(language.code()))
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Self::Chinese => "简体中文",
            Self::English => "English",
            Self::Japanese => "日本語",
            Self::French => "Français",
            Self::Russian => "Русский",
            Self::Portuguese => "Português",
            Self::Arabic => "العربية",
        }
    }

    pub fn rtl(self) -> bool {
        self == Self::Arabic
    }

    pub fn tr(self, msgid: &str) -> &str {
        if self == Self::Chinese {
            return msgid;
        }
        MESSAGES
            .iter()
            .find(|message| message[0] == msgid)
            .map_or(msgid, |message| message[self.index()])
    }

    pub fn text(self, msgid: &str) -> String {
        crate::bidi::display(self.tr(msgid), self.rtl())
    }

    pub fn format(self, msgid: &str, values: &[&str]) -> String {
        crate::bidi::display(&self.format_logical(msgid, values), self.rtl())
    }

    pub fn format_logical(self, msgid: &str, values: &[&str]) -> String {
        let mut segments = self.tr(msgid).split('{');
        let mut logical = String::from(segments.next().unwrap_or_default());
        for segment in segments {
            if let Some((parameter, suffix)) = segment.split_once('}')
                && let Some(value) = parameter
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| values.get(index))
            {
                logical.push_str(value);
                logical.push_str(suffix);
            } else {
                logical.push('{');
                logical.push_str(segment);
            }
        }
        logical
    }

    pub fn metadata_logical(self, source_label: &str) -> String {
        if let Some(label) = source_label.strip_prefix("波段 ") {
            let (number, qualifier) = label.split_once(' ').unwrap_or((label, ""));
            if !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit()) {
                match qualifier {
                    "" => return self.format_logical("波段 {0}", &[number]),
                    "金字塔" => return self.format_logical("波段 {0} 金字塔", &[number]),
                    "色表" => return self.format_logical("波段 {0} 色表", &[number]),
                    "像元" => return self.format_logical("波段 {0} 像元", &[number]),
                    _ => {
                        if let Some(domain) = qualifier
                            .strip_prefix("· ")
                            .filter(|value| !value.is_empty())
                        {
                            return self.format_logical("波段 {0} · {1}", &[number, domain]);
                        }
                    }
                }
            }
        }
        self.tr(source_label).to_owned()
    }

    pub fn metadata_value<'a>(self, key: &str, value: &'a str) -> Option<&'a str> {
        let msgid = match (key, value) {
            ("掩膜", "数据集掩膜") | ("预览值", "实部") => value,
            ("BYTE_ORDER", "Little endian") => "小端序",
            ("BYTE_ORDER", "Big endian") => "大端序",
            ("BYTE_ORDER", "Unknown") => "未知",
            _ => return None,
        };
        Some(self.tr(msgid))
    }
}

// Column order matches Language::ALL. GDAL identifiers remain valid fallback labels.
const MESSAGES: &[[&str; 7]] = &[
    // Window, toolbar, and presentation controls.
    [
        "N's 栅格查看器",
        "N's Raster Viewer",
        "N's ラスター ビューアー",
        "Visionneuse raster de N",
        "Просмотр растров N",
        "Visualizador de rasters de N",
        "عارض البيانات النقطية من N",
    ],
    [
        "打开栅格文件",
        "Open raster file",
        "ラスター ファイルを開く",
        "Ouvrir un fichier raster",
        "Открыть растровый файл",
        "Abrir arquivo raster",
        "فتح ملف بيانات نقطية",
    ],
    [
        "所有文件",
        "All files",
        "すべてのファイル",
        "Tous les fichiers",
        "Все файлы",
        "Todos os arquivos",
        "كل الملفات",
    ],
    [
        "打开文件",
        "Open file",
        "ファイルを開く",
        "Ouvrir un fichier",
        "Открыть файл",
        "Abrir arquivo",
        "فتح ملف",
    ],
    [
        "打开文件（Ctrl+O）",
        "Open file (Ctrl+O)",
        "ファイルを開く（Ctrl+O）",
        "Ouvrir un fichier (Ctrl+O)",
        "Открыть файл (Ctrl+O)",
        "Abrir arquivo (Ctrl+O)",
        "فتح ملف (Ctrl+O)",
    ],
    [
        "适合窗口",
        "Fit to window",
        "ウィンドウに合わせる",
        "Ajuster à la fenêtre",
        "Вписать в окно",
        "Ajustar à janela",
        "ملاءمة للنافذة",
    ],
    [
        "将栅格居中并适合窗口（F）",
        "Center the raster and fit it to the window (F)",
        "ラスターを中央に配置してウィンドウに合わせる（F）",
        "Centrer le raster et l’ajuster à la fenêtre (F)",
        "Центрировать растр и вписать его в окно (F)",
        "Centralizar o raster e ajustá-lo à janela (F)",
        "توسيط البيانات النقطية وملاءمتها للنافذة (F)",
    ],
    [
        "读取测速",
        "Read benchmark",
        "読み取り速度を計測",
        "Mesurer la lecture",
        "Тест чтения",
        "Medir tempo de leitura",
        "قياس زمن القراءة",
    ],
    [
        "按当前波段模式，采样栅格左上角宽、高各约三分之一的窗口，按预览区尺寸生成图像。计时包含重新打开文件、读取采样、必要的色阶拉伸以及生成预览图像。",
        "Samples the upper-left window at about one-third of the raster width and height using the current band mode. The timer includes reopening the file, reading the sample, any needed contrast stretch, and generating an image sized to the preview area.",
        "現在のバンドモードで、ラスターの左上から幅と高さがそれぞれ約 3 分の 1 の領域を読み取ります。計測にはファイルを開き直す時間、読み取り、必要な階調ストレッチ、プレビュー領域に合わせた画像生成が含まれます。",
        "Échantillonne le coin supérieur gauche sur environ un tiers de la largeur et de la hauteur du raster, avec le mode de bandes actif. Le chronométrage couvre la réouverture du fichier, la lecture, l’étirement du contraste si nécessaire et la génération d’une image à la taille de l’aperçu.",
        "В текущем режиме каналов считывается окно в левом верхнем углу размером примерно в треть ширины и высоты растра. Замер включает повторное открытие файла, чтение, растяжение контраста при необходимости и создание изображения под размер области просмотра.",
        "Amostra o canto superior esquerdo com cerca de um terço da largura e da altura do raster no modo de bandas atual. A medição inclui reabrir o arquivo, ler a amostra, ajustar o contraste se necessário e gerar uma imagem no tamanho da prévia.",
        "تؤخذ عينة من الزاوية العلوية اليسرى بعرض وارتفاع يقاربان ثلث عرض البيانات النقطية وارتفاعها وفق وضع النطاقات الحالي. يشمل القياس إعادة فتح الملف وقراءة العينة وتوسيع نطاق التباين عند الحاجة وإنشاء صورة بحجم منطقة المعاينة.",
    ],
    [
        "导出元数据",
        "Export metadata",
        "メタデータをエクスポート",
        "Exporter les métadonnées",
        "Экспорт метаданных",
        "Exportar metadados",
        "تصدير البيانات الوصفية",
    ],
    [
        "选择元数据导出目录",
        "Choose a metadata export folder",
        "メタデータの出力フォルダーを選択",
        "Choisir le dossier d’export des métadonnées",
        "Выберите папку для экспорта метаданных",
        "Escolher a pasta de exportação de metadados",
        "اختيار مجلد لتصدير البيانات الوصفية",
    ],
    [
        "元数据已导出 {0}",
        "Metadata exported to {0}",
        "メタデータの出力先 {0}",
        "Métadonnées exportées vers {0}",
        "Метаданные экспортированы в {0}",
        "Metadados exportados para {0}",
        "تم تصدير البيانات الوصفية إلى \u{2066}{0}\u{2069}",
    ],
    [
        "元数据导出失败",
        "Metadata export failed",
        "メタデータのエクスポートに失敗",
        "Échec de l’export des métadonnées",
        "Ошибка экспорта метаданных",
        "Falha ao exportar os metadados",
        "تعذر تصدير البيانات الوصفية",
    ],
    [
        "复制章节 {0}",
        "Copy section {0}",
        "セクション「{0}」をコピー",
        "Copier la section {0}",
        "Копировать раздел {0}",
        "Copiar a seção {0}",
        "نسخ القسم {0}",
    ],
    [
        "已复制",
        "Copied",
        "コピーしました",
        "Copié",
        "Скопировано",
        "Copiado",
        "تم النسخ",
    ],
    [
        "关闭文件",
        "Close file",
        "ファイルを閉じる",
        "Fermer le fichier",
        "Закрыть файл",
        "Fechar arquivo",
        "إغلاق الملف",
    ],
    [
        "浅色",
        "Light",
        "ライト",
        "Clair",
        "Светлая",
        "Claro",
        "فاتح",
    ],
    [
        "深色",
        "Dark",
        "ダーク",
        "Sombre",
        "Тёмная",
        "Escuro",
        "داكن",
    ],
    [
        "切换界面色调",
        "Switch color theme",
        "配色テーマを切り替える",
        "Changer de thème",
        "Сменить тему оформления",
        "Alterar tema de cores",
        "تبديل نسق الألوان",
    ],
    [
        "语言",
        "Language",
        "言語",
        "Langue",
        "Язык",
        "Idioma",
        "اللغة",
    ],
    [
        "复制值",
        "Copy value",
        "値をコピー",
        "Copier la valeur",
        "Копировать значение",
        "Copiar valor",
        "نسخ القيمة",
    ],
    // Status bar, preview, and dialogs.
    [
        "屏幕像素与栅格像素之比",
        "Ratio of screen pixels to raster pixels",
        "画面ピクセルとラスターピクセルの比率",
        "Rapport entre les pixels de l’écran et ceux du raster",
        "Отношение пикселей экрана к пикселям растра",
        "Relação entre pixels da tela e pixels do raster",
        "نسبة بكسلات الشاشة إلى بكسلات البيانات النقطية",
    ],
    [
        "测速中",
        "Benchmarking",
        "計測中",
        "Mesure en cours",
        "Идёт тест чтения",
        "Medição em andamento",
        "القياس قيد التنفيذ",
    ],
    [
        "测速 {0}",
        "Read time {0}",
        "読み取り時間 {0}",
        "Temps de lecture {0}",
        "Время чтения {0}",
        "Tempo de leitura {0}",
        "زمن القراءة \u{2066}{0}\u{2069}",
    ],
    [
        "左上角 {0} × {1} px → {2} × {3} px",
        "Upper-left {0} × {1} px → {2} × {3} px",
        "左上 {0} × {1} px → {2} × {3} px",
        "Coin supérieur gauche {0} × {1} px → {2} × {3} px",
        "Верхний левый угол {0} × {1} px → {2} × {3} px",
        "Canto superior esquerdo {0} × {1} px → {2} × {3} px",
        "الزاوية العلوية اليسرى \u{2066}{0} × {1} px → {2} × {3} px\u{2069}",
    ],
    [
        "测速失败",
        "Benchmark failed",
        "計測に失敗",
        "Échec de la mesure",
        "Ошибка теста чтения",
        "Falha na medição",
        "تعذر القياس",
    ],
    [
        "正在打开文件",
        "Opening file",
        "ファイルを開いています",
        "Ouverture du fichier",
        "Открытие файла",
        "Abrindo arquivo",
        "جار فتح الملف",
    ],
    [
        "正在读取预览",
        "Reading preview",
        "プレビューを読み取っています",
        "Lecture de l’aperçu",
        "Чтение предпросмотра",
        "Lendo prévia",
        "جار قراءة المعاينة",
    ],
    [
        "打开失败",
        "Open failed",
        "ファイルを開けませんでした",
        "Échec de l’ouverture",
        "Ошибка открытия",
        "Falha ao abrir",
        "تعذر الفتح",
    ],
    [
        "预览读取失败，按 F 重试",
        "Preview read failed. Press F to retry.",
        "プレビューを読み取れませんでした。F キーで再試行します。",
        "Impossible de lire l’aperçu. Appuyez sur F pour réessayer.",
        "Ошибка чтения предпросмотра. Нажмите F для повтора.",
        "Falha ao ler a prévia. Pressione F para tentar novamente.",
        "تعذرت قراءة المعاينة. اضغط F لإعادة المحاولة.",
    ],
    [
        "仅元数据",
        "Metadata only",
        "メタデータのみ",
        "Métadonnées seules",
        "Только метаданные",
        "Somente metadados",
        "البيانات الوصفية فقط",
    ],
    [
        "文件超过 1 GiB，且未包含金字塔，因此只读取元数据。",
        "The file exceeds 1 GiB and has no overviews. Only metadata is available.",
        "ファイルが 1 GiB を超えており、ピラミッドがないため、メタデータのみ読み取ります。",
        "Le fichier dépasse 1 GiB et ne contient aucune pyramide. Seules les métadonnées sont disponibles.",
        "Файл больше 1 GiB и не содержит пирамид. Доступны только метаданные.",
        "O arquivo excede 1 GiB e não contém pirâmides. Somente os metadados estão disponíveis.",
        "يتجاوز حجم الملف \u{2066}1 GiB\u{2069} ولا يحتوي على مستويات عرض هرمية. تتوفر البيانات الوصفية فقط.",
    ],
    [
        "视图位于栅格范围外",
        "View is outside the raster extent",
        "表示範囲がラスターの範囲外にあります",
        "La vue se trouve hors de l’emprise du raster",
        "Область просмотра за пределами растра",
        "A visualização está fora da extensão do raster",
        "العرض خارج نطاق البيانات النقطية",
    ],
    [
        "就绪",
        "Ready",
        "準備完了",
        "Prêt",
        "Готово",
        "Pronto",
        "جاهز",
    ],
    [
        "未打开文件",
        "No file open",
        "ファイルが開かれていません",
        "Aucun fichier ouvert",
        "Файл не открыт",
        "Nenhum arquivo aberto",
        "لا يوجد ملف مفتوح",
    ],
    [
        "影像预览",
        "Image preview",
        "画像プレビュー",
        "Aperçu de l’image",
        "Предпросмотр изображения",
        "Prévia da imagem",
        "معاينة الصورة",
    ],
    [
        "无法打开文件",
        "Could not open file",
        "ファイルを開けません",
        "Impossible d’ouvrir le fichier",
        "Не удалось открыть файл",
        "Não foi possível abrir o arquivo",
        "تعذر فتح الملف",
    ],
    [
        "选择其他文件",
        "Choose another file",
        "別のファイルを選択",
        "Choisir un autre fichier",
        "Выбрать другой файл",
        "Escolher outro arquivo",
        "اختيار ملف آخر",
    ],
    [
        "无法生成预览",
        "Could not generate preview",
        "プレビューを生成できません",
        "Impossible de générer l’aperçu",
        "Не удалось создать предпросмотр",
        "Não foi possível gerar a prévia",
        "تعذر توليد المعاينة",
    ],
    [
        "重试预览",
        "Retry preview",
        "プレビューを再試行",
        "Réessayer l’aperçu",
        "Повторить предпросмотр",
        "Tentar gerar a prévia novamente",
        "إعادة محاولة المعاينة",
    ],
    [
        "仅查看元数据",
        "Viewing metadata only",
        "メタデータのみ表示",
        "Consultation des métadonnées seules",
        "Просмотр только метаданных",
        "Visualizando somente metadados",
        "عرض البيانات الوصفية فقط",
    ],
    [
        "正在生成预览",
        "Generating preview",
        "プレビューを生成しています",
        "Génération de l’aperçu",
        "Создание предпросмотра",
        "Gerando prévia",
        "جار توليد المعاينة",
    ],
    [
        "GeoTIFF（.tif、.tiff）、ERDAS IMG（.img）、ENVI（.img + .hdr）",
        "GeoTIFF (.tif, .tiff), ERDAS IMG (.img), ENVI (.img + .hdr)",
        "GeoTIFF（.tif、.tiff）、ERDAS IMG（.img）、ENVI（.img + .hdr）",
        "GeoTIFF (.tif, .tiff), ERDAS IMG (.img), ENVI (.img + .hdr)",
        "GeoTIFF (.tif, .tiff), ERDAS IMG (.img), ENVI (.img + .hdr)",
        "GeoTIFF (.tif, .tiff), ERDAS IMG (.img), ENVI (.img + .hdr)",
        "GeoTIFF (.tif, .tiff)، ERDAS IMG (.img)، ENVI (.img + .hdr)",
    ],
    [
        "选择文件",
        "Choose file",
        "ファイルを選択",
        "Choisir un fichier",
        "Выбрать файл",
        "Escolher arquivo",
        "اختيار ملف",
    ],
    [
        "也可将文件拖到窗口",
        "You can also drop a file into the window",
        "ファイルをウィンドウにドロップすることもできます",
        "Vous pouvez aussi déposer un fichier dans la fenêtre",
        "Можно также перетащить файл в окно",
        "Você também pode soltar um arquivo na janela",
        "يمكنك أيضا إسقاط ملف في النافذة",
    ],
    [
        "无法初始化显示窗口。",
        "Could not initialize the display window.",
        "表示ウィンドウを初期化できません。",
        "Impossible d’initialiser la fenêtre d’affichage.",
        "Не удалось инициализировать окно просмотра.",
        "Não foi possível inicializar a janela de exibição.",
        "تعذرت تهيئة نافذة العرض.",
    ],
    // Band display controls.
    [
        "原始显示",
        "Original display",
        "元の表示",
        "Affichage d’origine",
        "Исходное отображение",
        "Exibição original",
        "العرض الأصلي",
    ],
    [
        "RGB 合成",
        "RGB composite",
        "RGB 合成",
        "Composition RVB",
        "Композит RGB",
        "Composição RGB",
        "تركيب RGB",
    ],
    [
        "单波段",
        "Single band",
        "単一バンド",
        "Bande unique",
        "Один канал",
        "Banda única",
        "نطاق واحد",
    ],
    ["模式", "Mode", "モード", "Mode", "Режим", "Modo", "الوضع"],
    [
        "波段",
        "Band",
        "バンド",
        "Bande",
        "Канал",
        "Banda",
        "النطاق",
    ],
    [
        "波段 {0}",
        "Band {0}",
        "バンド {0}",
        "Bande {0}",
        "Канал {0}",
        "Banda {0}",
        "النطاق {0}",
    ],
    [
        "无可用波段",
        "No bands available",
        "利用可能なバンドがありません",
        "Aucune bande disponible",
        "Нет доступных каналов",
        "Nenhuma banda disponível",
        "لا توجد نطاقات متاحة",
    ],
    [
        "灰度",
        "Grayscale",
        "グレースケール",
        "Niveaux de gris",
        "Оттенки серого",
        "Tons de cinza",
        "تدرج رمادي",
    ],
    ["红色", "Red", "赤", "Rouge", "Красный", "Vermelho", "أحمر"],
    ["绿色", "Green", "緑", "Vert", "Зелёный", "Verde", "أخضر"],
    ["蓝色", "Blue", "青", "Bleu", "Синий", "Azul", "أزرق"],
    [
        "透明度",
        "Alpha",
        "アルファ",
        "Alpha",
        "Альфа-канал",
        "Alfa",
        "ألفا",
    ],
    [
        "调色板",
        "Palette",
        "パレット",
        "Palette",
        "Палитра",
        "Paleta",
        "لوحة الألوان",
    ],
    [
        "未指定",
        "Unspecified",
        "未指定",
        "Non spécifié",
        "Не задано",
        "Não especificado",
        "غير محدد",
    ],
    // Metadata panel and app-authored labels from the raster readers.
    [
        "栅格元数据",
        "Raster metadata",
        "ラスター メタデータ",
        "Métadonnées du raster",
        "Метаданные растра",
        "Metadados do raster",
        "البيانات الوصفية للبيانات النقطية",
    ],
    [
        "正在读取元数据…",
        "Reading metadata…",
        "メタデータを読み取っています…",
        "Lecture des métadonnées…",
        "Чтение метаданных…",
        "Lendo metadados…",
        "جار قراءة البيانات الوصفية…",
    ],
    [
        "打开栅格文件后查看元数据",
        "Open a raster file to view its metadata",
        "ラスター ファイルを開くとメタデータを確認できます",
        "Ouvrez un fichier raster pour consulter ses métadonnées",
        "Откройте растровый файл, чтобы просмотреть его метаданные",
        "Abra um arquivo raster para consultar seus metadados",
        "افتح ملف بيانات نقطية لعرض بياناته الوصفية",
    ],
    [
        "数据集",
        "Dataset",
        "データセット",
        "Jeu de données",
        "Набор данных",
        "Conjunto de dados",
        "مجموعة البيانات",
    ],
    [
        "数据集详情",
        "Dataset details",
        "データセットの詳細",
        "Détails du jeu de données",
        "Сведения о наборе данных",
        "Detalhes do conjunto de dados",
        "تفاصيل مجموعة البيانات",
    ],
    [
        "文件名",
        "File name",
        "ファイル名",
        "Nom du fichier",
        "Имя файла",
        "Nome do arquivo",
        "اسم الملف",
    ],
    [
        "格式",
        "Format",
        "形式",
        "Format",
        "Формат",
        "Formato",
        "التنسيق",
    ],
    [
        "像素尺寸",
        "Dimensions in pixels",
        "ピクセル単位の寸法",
        "Dimensions en pixels",
        "Размер в пикселях",
        "Dimensões em pixels",
        "الأبعاد بالبكسل",
    ],
    [
        "波段数",
        "Band count",
        "バンド数",
        "Nombre de bandes",
        "Количество каналов",
        "Número de bandas",
        "عدد النطاقات",
    ],
    [
        "文件大小",
        "File size",
        "ファイル サイズ",
        "Taille du fichier",
        "Размер файла",
        "Tamanho do arquivo",
        "حجم الملف",
    ],
    [
        "{0} 字节",
        "{0} bytes",
        "{0} バイト",
        "{0} octets",
        "{0} байт",
        "{0} bytes",
        "{0} بايت",
    ],
    [
        "文件路径",
        "File path",
        "ファイル パス",
        "Chemin du fichier",
        "Путь к файлу",
        "Caminho do arquivo",
        "مسار الملف",
    ],
    [
        "波段信息 ({0})",
        "Band information ({0})",
        "バンド情報 ({0})",
        "Informations sur les bandes ({0})",
        "Сведения о каналах ({0})",
        "Informações das bandas ({0})",
        "معلومات النطاقات ({0})",
    ],
    [
        "金字塔 ({0})",
        "Overviews ({0})",
        "ピラミッド ({0})",
        "Pyramides ({0})",
        "Пирамиды ({0})",
        "Pirâmides ({0})",
        "مستويات العرض الهرمية ({0})",
    ],
    [
        "无金字塔",
        "No overviews",
        "ピラミッドなし",
        "Aucune pyramide",
        "Пирамиды отсутствуют",
        "Sem pirâmides",
        "لا توجد مستويات عرض هرمية",
    ],
    [
        "级别 {0}",
        "Level {0}",
        "レベル {0}",
        "Niveau {0}",
        "Уровень {0}",
        "Nível {0}",
        "المستوى {0}",
    ],
    [
        "外部金字塔",
        "External overviews",
        "外部ピラミッド",
        "Pyramides externes",
        "Внешние пирамиды",
        "Pirâmides externas",
        "مستويات عرض هرمية خارجية",
    ],
    [
        "读取状态",
        "Read status",
        "読み取り状態",
        "État de la lecture",
        "Состояние чтения",
        "Status da leitura",
        "حالة القراءة",
    ],
    [
        "驱动",
        "Driver",
        "ドライバー",
        "Pilote",
        "Драйвер",
        "Driver",
        "برنامج التشغيل",
    ],
    [
        "栅格尺寸",
        "Raster dimensions",
        "ラスターの寸法",
        "Dimensions du raster",
        "Размер растра",
        "Dimensões do raster",
        "أبعاد البيانات النقطية",
    ],
    [
        "文件大小 (字节)",
        "File size (bytes)",
        "ファイル サイズ（バイト）",
        "Taille du fichier (octets)",
        "Размер файла (байт)",
        "Tamanho do arquivo (bytes)",
        "حجم الملف (بايت)",
    ],
    [
        "金字塔",
        "Overviews",
        "ピラミッド",
        "Pyramides",
        "Пирамиды",
        "Pirâmides",
        "مستويات العرض الهرمية",
    ],
    [
        "文件列表",
        "File list",
        "ファイル一覧",
        "Liste des fichiers",
        "Список файлов",
        "Lista de arquivos",
        "قائمة الملفات",
    ],
    [
        "坐标参考系",
        "Coordinate reference system",
        "座標参照系",
        "Système de coordonnées de référence",
        "Система координат",
        "Sistema de referência de coordenadas",
        "النظام المرجعي للإحداثيات",
    ],
    [
        "仿射变换",
        "Affine transform",
        "アフィン変換",
        "Transformation affine",
        "Аффинное преобразование",
        "Transformação afim",
        "التحويل التآلفي",
    ],
    [
        "原点",
        "Origin",
        "原点",
        "Origine",
        "Начало координат",
        "Origem",
        "نقطة الأصل",
    ],
    [
        "像元尺寸 (X, Y)",
        "Pixel size (X, Y)",
        "ピクセル サイズ（X, Y）",
        "Taille du pixel (X, Y)",
        "Размер ячейки (X, Y)",
        "Tamanho do pixel (X, Y)",
        "حجم البكسل (X, Y)",
    ],
    [
        "旋转与剪切项 (X, Y)",
        "Rotation and shear terms (X, Y)",
        "回転とせん断の項（X, Y）",
        "Termes de rotation et de cisaillement (X, Y)",
        "Компоненты поворота и сдвига (X, Y)",
        "Termos de rotação e cisalhamento (X, Y)",
        "حدود الدوران والقص (X, Y)",
    ],
    [
        "系数",
        "Coefficients",
        "係数",
        "Coefficients",
        "Коэффициенты",
        "Coeficientes",
        "المعاملات",
    ],
    [
        "角点与中心坐标",
        "Corner and center coordinates",
        "四隅と中心の座標",
        "Coordonnées des coins et du centre",
        "Координаты углов и центра",
        "Coordenadas dos cantos e do centro",
        "إحداثيات الزوايا والمركز",
    ],
    [
        "角点与中心像素坐标",
        "Corner and center pixel coordinates",
        "四隅と中心のピクセル座標",
        "Coordonnées en pixels des coins et du centre",
        "Пиксельные координаты углов и центра",
        "Coordenadas em pixels dos cantos e do centro",
        "إحداثيات البكسل للزوايا والمركز",
    ],
    [
        "左上",
        "Upper left",
        "左上",
        "Haut gauche",
        "Верхний левый угол",
        "Superior esquerdo",
        "أعلى اليسار",
    ],
    [
        "右上",
        "Upper right",
        "右上",
        "Haut droit",
        "Верхний правый угол",
        "Superior direito",
        "أعلى اليمين",
    ],
    [
        "左下",
        "Lower left",
        "左下",
        "Bas gauche",
        "Нижний левый угол",
        "Inferior esquerdo",
        "أسفل اليسار",
    ],
    [
        "右下",
        "Lower right",
        "右下",
        "Bas droit",
        "Нижний правый угол",
        "Inferior direito",
        "أسفل اليمين",
    ],
    [
        "中心",
        "Center",
        "中央",
        "Centre",
        "Центр",
        "Centro",
        "المركز",
    ],
    [
        "最小值",
        "Minimum",
        "最小値",
        "Minimum",
        "Минимум",
        "Mínimo",
        "القيمة الصغرى",
    ],
    [
        "最大值",
        "Maximum",
        "最大値",
        "Maximum",
        "Максимум",
        "Máximo",
        "القيمة الكبرى",
    ],
    [
        "元数据",
        "Metadata",
        "メタデータ",
        "Métadonnées",
        "Метаданные",
        "Metadados",
        "البيانات الوصفية",
    ],
    [
        "数据集掩膜",
        "Dataset mask",
        "データセット マスク",
        "Masque du jeu de données",
        "Маска набора данных",
        "Máscara do conjunto de dados",
        "قناع مجموعة البيانات",
    ],
    [
        "掩膜",
        "Mask",
        "マスク",
        "Masque",
        "Маска",
        "Máscara",
        "القناع",
    ],
    [
        "数据类型",
        "Data type",
        "データ型",
        "Type de données",
        "Тип данных",
        "Tipo de dados",
        "نوع البيانات",
    ],
    [
        "颜色解释",
        "Color interpretation",
        "色の解釈",
        "Interprétation des couleurs",
        "Интерпретация цвета",
        "Interpretação de cor",
        "تفسير الألوان",
    ],
    [
        "描述",
        "Description",
        "説明",
        "Description",
        "Описание",
        "Descrição",
        "الوصف",
    ],
    [
        "块尺寸",
        "Block size",
        "ブロック サイズ",
        "Dimensions des blocs",
        "Размер блока",
        "Tamanho do bloco",
        "حجم الكتلة",
    ],
    [
        "色表条目",
        "Color table entries",
        "カラー テーブルの項目数",
        "Entrées de la table de couleurs",
        "Записи таблицы цветов",
        "Entradas da tabela de cores",
        "مدخلات جدول الألوان",
    ],
    [
        "比例",
        "Scale factor",
        "スケール係数",
        "Facteur d’échelle",
        "Коэффициент масштабирования",
        "Fator de escala",
        "معامل القياس",
    ],
    [
        "偏移",
        "Offset",
        "オフセット",
        "Décalage",
        "Смещение",
        "Deslocamento",
        "الإزاحة",
    ],
    [
        "单位",
        "Unit",
        "単位",
        "Unité",
        "Единица измерения",
        "Unidade",
        "الوحدة",
    ],
    [
        "预览值",
        "Preview values",
        "プレビュー値",
        "Valeurs de l’aperçu",
        "Значения предпросмотра",
        "Valores da prévia",
        "قيم المعاينة",
    ],
    [
        "实部",
        "Real component",
        "実部",
        "Partie réelle",
        "Действительная часть",
        "Parte real",
        "الجزء الحقيقي",
    ],
    [
        "小端序",
        "Little endian",
        "リトルエンディアン",
        "Petit-boutiste",
        "Младший байт первым",
        "Little endian",
        "البايت الأقل أهمية أولا",
    ],
    [
        "大端序",
        "Big endian",
        "ビッグエンディアン",
        "Gros-boutiste",
        "Старший байт первым",
        "Big endian",
        "البايت الأعلى أهمية أولا",
    ],
    [
        "未知",
        "Unknown",
        "不明",
        "Inconnu",
        "Неизвестно",
        "Desconhecida",
        "غير معروف",
    ],
    [
        "元数据读取状态",
        "Metadata read status",
        "メタデータの読み取り状態",
        "État de la lecture des métadonnées",
        "Состояние чтения метаданных",
        "Status da leitura dos metadados",
        "حالة قراءة البيانات الوصفية",
    ],
    [
        "地面控制点 (GCP)",
        "Ground control points (GCP)",
        "地上基準点（GCP）",
        "Points de contrôle au sol (GCP)",
        "Наземные опорные точки (GCP)",
        "Pontos de controle no terreno (GCP)",
        "نقاط التحكم الأرضية (GCP)",
    ],
    [
        "等效仿射系数",
        "Equivalent affine coefficients",
        "等価なアフィン変換の係数",
        "Coefficients affines équivalents",
        "Эквивалентные коэффициенты аффинного преобразования",
        "Coeficientes afins equivalentes",
        "معاملات التحويل التآلفي المكافئة",
    ],
    [
        "投影名称",
        "Projection name",
        "投影法名",
        "Nom de la projection",
        "Название проекции",
        "Nome da projeção",
        "اسم الإسقاط",
    ],
    [
        "地图单位",
        "Map units",
        "マップ単位",
        "Unités de la carte",
        "Единицы карты",
        "Unidades do mapa",
        "وحدات الخريطة",
    ],
    [
        "Imagine 投影编号",
        "Imagine projection code",
        "Imagine の投影コード",
        "Code de projection Imagine",
        "Код проекции Imagine",
        "Código da projeção Imagine",
        "رمز إسقاط Imagine",
    ],
    [
        "UTM 分区",
        "UTM zone",
        "UTM ゾーン",
        "Zone UTM",
        "Зона UTM",
        "Zona UTM",
        "نطاق UTM",
    ],
    [
        "Imagine 投影参数",
        "Imagine projection parameters",
        "Imagine の投影パラメーター",
        "Paramètres de projection Imagine",
        "Параметры проекции Imagine",
        "Parâmetros da projeção Imagine",
        "معلمات إسقاط Imagine",
    ],
    [
        "椭球体",
        "Ellipsoid",
        "楕円体",
        "Ellipsoïde",
        "Эллипсоид",
        "Elipsoide",
        "المجسم الإهليلجي",
    ],
    [
        "椭球长半轴",
        "Ellipsoid semi-major axis",
        "楕円体の長半径",
        "Demi-grand axe de l’ellipsoïde",
        "Большая полуось эллипсоида",
        "Semieixo maior do elipsoide",
        "نصف المحور الأكبر للمجسم الإهليلجي",
    ],
    [
        "椭球短半轴",
        "Ellipsoid semi-minor axis",
        "楕円体の短半径",
        "Demi-petit axe de l’ellipsoïde",
        "Малая полуось эллипсоида",
        "Semieixo menor do elipsoide",
        "نصف المحور الأصغر للمجسم الإهليلجي",
    ],
    [
        "基准面",
        "Datum",
        "測地基準系",
        "Datum géodésique",
        "Геодезический датум",
        "Datum geodésico",
        "المرجع الجيوديسي",
    ],
    [
        "波段 {0} · {1}",
        "Band {0} · {1}",
        "バンド {0} · {1}",
        "Bande {0} · {1}",
        "Канал {0} · {1}",
        "Banda {0} · {1}",
        "النطاق {0} · \u{2068}{1}\u{2069}",
    ],
    [
        "波段 {0} 金字塔",
        "Band {0} overviews",
        "バンド {0} のピラミッド",
        "Pyramides de la bande {0}",
        "Пирамиды канала {0}",
        "Pirâmides da banda {0}",
        "مستويات العرض الهرمية للنطاق {0}",
    ],
    [
        "波段 {0} 色表",
        "Band {0} color table",
        "バンド {0} のカラー テーブル",
        "Table de couleurs de la bande {0}",
        "Таблица цветов канала {0}",
        "Tabela de cores da banda {0}",
        "جدول ألوان النطاق {0}",
    ],
    [
        "波段 {0} 像元",
        "Band {0} pixels",
        "バンド {0} のピクセル",
        "Pixels de la bande {0}",
        "Пиксели канала {0}",
        "Pixels da banda {0}",
        "بكسلات النطاق {0}",
    ],
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_tags_round_trip() {
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
            assert_eq!(Language::ALL[language.index()], language);
            assert!(!language.native_name().is_empty());
            assert_eq!(language.rtl(), language == Language::Arabic);
        }
        assert_eq!(Language::default(), Language::Chinese);
        assert_eq!(Language::from_code("zh"), Some(Language::Chinese));
        assert_eq!(Language::from_code("bad-tag"), None);
    }

    #[test]
    fn formats_arguments_once_and_preserves_unknown_metadata() {
        let english = Language::English;
        assert_eq!(english.text("打开文件"), "Open file");
        assert_eq!(english.metadata_logical("波段 12"), "Band 12");
        assert_eq!(
            english.metadata_logical("波段 12 · IMAGE_STRUCTURE"),
            "Band 12 · IMAGE_STRUCTURE"
        );
        assert_eq!(
            english.metadata_logical("波段 12 色表"),
            "Band 12 color table"
        );
        assert_eq!(
            english.metadata_logical("STATISTICS_MINIMUM"),
            "STATISTICS_MINIMUM"
        );
        assert_eq!(english.metadata_logical("波段 自定义"), "波段 自定义");
        assert_eq!(
            english.metadata_value("预览值", "实部"),
            Some("Real component")
        );
        assert_eq!(
            Language::Chinese.metadata_value("BYTE_ORDER", "Big endian"),
            Some("大端序")
        );
        assert_eq!(english.metadata_value("描述", "实部"), None);
        assert_eq!(english.format("{0} {1}", &["{1}", "123"]), "{1} 123");
        assert_eq!(english.format("{1} {0}", &["123", "456"]), "456 123");
        assert_eq!(english.format("{0} {2}", &["123"]), "123 {2}");
    }

    #[test]
    fn messages_keep_all_numbered_placeholders_in_every_language() {
        let mut ids = std::collections::HashSet::new();
        for message in MESSAGES {
            assert!(
                ids.insert(message[0]),
                "Duplicate message ID: {}",
                message[0]
            );
            let placeholders = |text: &str| {
                let mut indexes: Vec<_> = text
                    .split('{')
                    .skip(1)
                    .filter_map(|part| part.split_once('}')?.0.parse::<usize>().ok())
                    .collect();
                indexes.sort_unstable();
                indexes
            };
            for (language, translation) in Language::ALL.into_iter().zip(message) {
                assert!(
                    !translation.trim().is_empty(),
                    "{}: {}",
                    language.code(),
                    message[0]
                );
                assert_eq!(
                    placeholders(translation),
                    placeholders(message[0]),
                    "{}: {}",
                    language.code(),
                    message[0]
                );
            }
        }
    }

    #[test]
    fn arabic_benchmark_keeps_dimension_order() {
        let tooltip = Language::Arabic.format(
            "左上角 {0} × {1} px → {2} × {3} px",
            &["127", "191", "256", "512"],
        );
        assert!(tooltip.contains("127 × 191 px → 256 × 512 px"));
        assert!(!tooltip.contains(['\u{2066}', '\u{2069}']));
    }
}
