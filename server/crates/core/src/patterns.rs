// 前の PowerShell 版（owned-core.ps1 など）の正規表現を、そのまま写したもの（段 8 までは、テストが前の版と同じかを確かめていた）
// .NET と fancy-regex で書き方の違いはない（後ろを見る (?<!...) も使える）

/// RJ 番号など（$script:CodeRe）。1 つ目の組が番号
pub const CODE: &str = r#"(?<![A-Za-z0-9])((?:RJ|VJ|BJ|RE)\d{6,8})(?![0-9])"#;

/// 続き物を見分ける印（$script:SequelMarkRe）
pub const SEQUEL_MARK: &str = r#"前編|中編|後編|完結編|上巻|中巻|下巻|第\s*[0-9一二三四五六七八九十]+\s*[章話部巻幕夜]|(?<![a-z])(?:part|vol|volume|episode|ep|chapter|season)\.?\s*\d+(?![0-9])"#;

/// 版の種類を表す語（Normalize-Title で外す）
pub const EDITION_WORDS: &str =
    r#"体験版|完全版|製品版|dl版|パッケージ版|日本語版|(?<![a-z])(?:trial|demo|english|translation|patch)(?![a-z])"#;

/// ゲームの中によくあるフォルダ（$script:GameInternalDirRe。候補にせず、中にも入らない）
pub const GAME_INTERNAL_DIR: &str = r#"^(?:www|data|save|saves|savedata|audio|bgm|se|sound|sounds|music|movie|movies|video|img|image|images|graphics|pictures|fonts?|js|css|locales|swiftshader|system|game|lib|libs|plugins?|icons?|effects|monobleedingedge|.+_data)$"#;

/// ドライブの直下にある、Windows が使う隠しフォルダ（$script:SystemDirRe。開けなくてよい）
pub const SYSTEM_DIR: &str =
    r#"^(?:System Volume Information|\$RECYCLE\.BIN|Recovery|Config\.Msi|\$WinREAgent|\$SysReset|\$Windows\.~BT|\$Windows\.~WS)$"#;

/// AS Patch Finder の TSV で、題名を読む列（ConvertFrom-ASRows の $cur.Title）
pub const AS_TITLE_COLUMN: &str = "タイトル";

/// ゲームではない exe（owned-library.ps1 の $script:NotGameExeRe。大文字小文字は区別しない）
pub const NOT_GAME_EXE: &str = r#"^(?:unins\d*|uninstall(?:er)?|setup|install(?:er)?|unitycrashhandler(?:32|64)?|crashpad_handler|notification_helper|vc_?redist.*|dxsetup|dxwebsetup|nwjc|payload|zsync|zsyncmake)\.exe$"#;

/// ゲーム本体ではないもの（owned-dedupe.ps1 の $script:PatchNameRe。(?i) 付き）
pub const PATCH_NAME: &str = r#"(?i)翻訳|パッチ|日本語化|英語化|特典|おまけ|サントラ|画集|設定資料|アップデート|差分|追加|(?<![a-z])(?:eng?|jpn?|jp|mtl|chs|cht|kor)?(?:patch(?:es)?|translations?|bonus(?:es)?|soundtracks?|updates?|ost|dlc)(?![a-z])"#;

/// PATCH_NAME のうち、当てるもの（パッチ・翻訳など）でなく、別に付いてくるもの（「届いたもの」で使う。(?i) 付き）
pub const EXTRA_NAME: &str = r#"(?i)特典|おまけ|サントラ|画集|設定資料|(?<![a-z])(?:bonus(?:es)?|soundtracks?|ost)(?![a-z])"#;

/// 分割アーカイブ（owned-dedupe.ps1 の $script:SplitArchiveRe。(?i) 付き）
pub const SPLIT_ARCHIVE: &str = r#"(?i)\.part\d+$"#;

/// 版の種類の語（owned-dedupe.ps1 の $script:EditionRe。小文字にした名前に、大文字小文字を区別して当てる）
pub const WORK_EDITION: &str = r#"体験版|完全版|製品版|dl版|パッケージ版|日本語版|英語版|中国語版|韓国語版|簡体|繁体|简体|繁體|中文|(?<![a-z])(?:trial|demo|english|eng|chinese|korean|translated|translation)(?![a-z])"#;

/// 体験版（owned-dedupe.ps1 の $script:TrialRe。小文字にした名前に当てる）
pub const TRIAL: &str = r#"体験版|(?<![a-z])(?:trial|demo)(?![a-z])"#;

/// readme らしいファイルの名前（owned-identify.ps1 の $script:ReadmeNameRe。大文字小文字は区別しない）
pub const README_NAME: &str = r#"^(?:read[\s_-]?me|はじめに|始めに|お読みください|およみください|最初にお読み|必ずお読み|必読|説明書|取扱説明書|取り扱い説明書|マニュアル|manual|このゲームについて|ゲームについて|ゲーム説明|操作説明)"#;

/// 見出しの付いた行（owned-identify.ps1 の $script:ReadmeLabelRe。大文字小文字は区別しない）
pub const README_LABEL: &str = r#"^[\s■□◆◇●○★☆・*#\-]*[【\[［]?\s*(?:作品名|作品タイトル|タイトル|ゲーム名|ゲームタイトル|ソフト名|製品名|title|game\s*title)\s*(?:[】\]］]\s*[:：]?|[:：])\s*(.+?)\s*$"#;

/// 行の頭と終わりの飾り（owned-identify.ps1 の $script:ReadmeDecoRe）
pub const README_DECO: &str = r#"^[\s■□◆◇●○★☆※=＝\-－─━_＿*＊#~〜・]+|[\s■□◆◇●○★☆※=＝\-－─━_＿*＊#~〜・]+$"#;

/// 手がかりにしない exe の名前（owned-rename.ps1 の $script:PlainExeRe。大文字小文字は区別しない）
pub const PLAIN_EXE: &str = r#"^(?:game|rpg_rt|nw|start|launch(?:er)?|play|main|app|run|config|settings?|notification_helper)$"#;

/// 検索する言葉から外す版の種類（owned-identify.ps1 の New-SearchTerm。(?i) 付き）
pub const SEARCH_EDITION: &str =
    r#"(?i)体験版|完全版|製品版|dl版|パッケージ版|日本語版|(?<![a-z])(?:trial|demo|english|translation|patch)(?![a-z])"#;
