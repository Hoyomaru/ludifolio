// DLsite の作品情報（サークル・ジャンル・発売日・短い説明・背景の画像・シリーズ・評価・年齢区分・作品の形式）。Heronite に渡す写し（heronite.rs）に入れる。
// 設定で「DLsite の作品の、Heronite に出す情報も取る」を選んだときだけ、表紙のあとに取る（Ludifolio の画面には出さない）。
// 中身は covers\info.json、背景は covers\<番号>_bg.jpg など。表紙とちがい、1 回に 1 件しか尋ねられない（送るのは番号だけ）

use crate::covers::{CoverFetch, CoverResult, DLSITE_CODE_RE, dlsite_image, now_text, save_image, sleep_ms};
use crate::error::ReadError;
use crate::jobs::JobCtx;
use crate::settings::read_saved;
use crate::title::upper_invariant;
use crate::values::get_ci;
use platform::clock;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 番号 1 つの作品情報（答えは配列。作品がなければ空の配列）
pub const DLSITE_PRODUCT_URL: &str = "https://www.dlsite.com/maniax/api/=/product.json?workno=";
/// 背景に使う見本の画像の大きさの上限（1 MB ほどのものが多い）
const BACKGROUND_MAX_MB: usize = 5;
/// 続けてこの数だけ取れなければ、つながらないとみなしてやめる
const GIVE_UP_AFTER: usize = 3;
/// info.json を保存する間（件。1 件ごとに書くと、そのたびに Heronite に渡す写しも作り直す）
const SAVE_EVERY: usize = 10;
/// 取る欄の番号。欄を足したら上げる（小さい番号で覚えている作品は、次に取り直す）。
/// 2：シリーズ・評価・年齢区分・作品の形式（4.13.0〜）
const FIELDS: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WorkInfo {
    /// サークルかブランド
    pub maker: String,
    pub genres: Vec<String>,
    /// 発売日（2026-12-01 の形。わからなければ空）
    pub released: String,
    /// 短い説明
    pub intro: String,
    /// 背景の画像（covers の中のファイル名。なければ空）
    pub background: String,
    /// シリーズの名前
    pub series: String,
    /// 買った人の評価（100 点満点。まだなければ 0）
    pub score: u32,
    /// 年齢区分（「全年齢」「R-15」「18禁」）
    pub age: String,
    /// 作品の形式（「ロールプレイング」など）
    pub kind: String,
    /// 取ったときの欄の番号（FIELDS。前の版の記録にはないので 0）
    pub fields: u32,
    /// DLsite に作品がなかった（次からは飛ばす）
    pub missing: bool,
    pub at: String,
}

/// 番号（大文字）→ 作品情報
pub type WorkInfos = BTreeMap<String, WorkInfo>;

pub fn info_path(covers: &Path) -> PathBuf {
    covers.join("info.json")
}

/// covers\info.json。ないとき・壊れているとき（横に写しを残す）は空。読めなければ Err
pub fn read_work_infos(covers: &Path) -> Result<WorkInfos, ReadError> {
    let Some(Value::Object(o)) = read_saved(&info_path(covers))? else {
        return Ok(WorkInfos::new());
    };
    Ok(o.into_iter()
        .filter_map(|(k, v)| Some((upper_invariant(&k), serde_json::from_value(v).ok()?)))
        .collect())
}

fn save_work_infos(covers: &Path, infos: &WorkInfos) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(infos).map_err(std::io::Error::other)?;
    crate::fsx::write_text_safely(&info_path(covers), &text)
}

fn text_of(o: &Map<String, Value>, name: &str) -> String {
    get_ci(o, name).and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

fn list_of<'a>(o: &'a Map<String, Value>, name: &str) -> impl Iterator<Item = &'a Map<String, Value>> {
    get_ci(o, name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
}

/// product.json の答え → 作品情報と、見本の画像の URL（img.dlsite.jp だけ）。作品がなければ None、形がちがえば Err
fn parse_product(json: &str) -> Result<Option<(WorkInfo, Vec<String>)>, String> {
    let v: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|e| format!("作品情報を読めません: {e}"))?;
    let list = v.as_array().ok_or("作品情報の形がちがいます")?;
    let Some(first) = list.first() else { return Ok(None) };
    let o = first.as_object().ok_or("作品情報の形がちがいます")?;
    let mut genres: Vec<String> = Vec::new();
    for g in list_of(o, "genres").map(|g| text_of(g, "name")) {
        if !g.is_empty() && !genres.contains(&g) {
            genres.push(g);
        }
    }
    // 「2026-12-01 16:00:00」の日付の所だけ
    let date = text_of(o, "regist_date");
    let released = date.split(' ').next().unwrap_or_default();
    let released = clock::parse_date(released).map_or(String::new(), |d| d.to_string());
    let info = WorkInfo {
        maker: text_of(o, "maker_name"),
        genres,
        released,
        intro: text_of(o, "intro_s").replace("\r\n", "\n"),
        series: text_of(o, "series_name"),
        // 星 5 つが 50
        score: get_ci(o, "rate_average_star")
            .and_then(Value::as_u64)
            .filter(|n| *n <= 50)
            .map_or(0, |n| n as u32 * 2),
        age: match get_ci(o, "age_category").and_then(Value::as_u64) {
            Some(1) => "全年齢",
            Some(2) => "R-15",
            Some(3) => "18禁",
            _ => "",
        }
        .into(),
        kind: text_of(o, "work_type_string"),
        fields: FIELDS,
        ..WorkInfo::default()
    };
    let images = list_of(o, "image_samples")
        .map(|i| dlsite_image(&text_of(i, "url")))
        .filter(|u| !u.is_empty())
        .collect();
    Ok(Some((info, images)))
}

/// codes のうち、まだ取っていない DLsite の作品の作品情報を取り、covers に保存する。
///   前の版で取った作品（欄が足りないもの）も取り直す。もう取ってある背景は、そのまま使う。
///   作品がなかったものは missing として覚え、次は飛ばす。つながらないものは覚えない（次に取り直す）。
///   背景は、見本の画像の 1 枚目（だめなら 2 枚目）。どちらもだめなら、背景なしで覚える。
///   ctx があれば進み具合を書き、やめるを見る（やめても、取れた分は残る）
pub fn update_work_infos(
    codes: &[String],
    covers: &Path,
    f: &dyn CoverFetch,
    gap_ms: u64,
    ctx: Option<&JobCtx>,
) -> std::io::Result<CoverResult> {
    std::fs::create_dir_all(covers)?;
    let mut infos = read_work_infos(covers)?;
    let mut keys: Vec<String> = Vec::new();
    for k in codes.iter().filter(|c| DLSITE_CODE_RE.is_match(c)).map(|c| upper_invariant(c)) {
        let taken = infos.get(&k).is_some_and(|i| i.missing || i.fields >= FIELDS);
        if !taken && !keys.contains(&k) {
            keys.push(k);
        }
    }
    let mut r = CoverResult::default();
    let mut errors = 0;
    let progress = |done: usize| {
        if let Some(c) = ctx {
            c.progress(done as i64, keys.len() as i64);
        }
    };
    progress(0);
    for (n, key) in keys.iter().enumerate() {
        if ctx.is_some_and(JobCtx::cancelled) {
            break;
        }
        if errors == GIVE_UP_AFTER {
            r.failed += keys.len() - n;
            break;
        }
        if n > 0 {
            sleep_ms(gap_ms);
        }
        match f.text(&format!("{DLSITE_PRODUCT_URL}{key}")).and_then(|t| parse_product(&t)) {
            Err(e) => {
                errors += 1;
                r.failed += 1;
                r.error = e;
                progress(n + 1);
                continue;
            }
            Ok(None) => {
                // 前に取ってあれば、その中身は残す（取ったあとに、お店からなくなった作品）
                match infos.get_mut(key) {
                    Some(old) => old.fields = FIELDS,
                    None => {
                        let gone = WorkInfo {
                            missing: true,
                            at: now_text(),
                            ..WorkInfo::default()
                        };
                        infos.insert(key.clone(), gone);
                    }
                }
                r.missing += 1;
            }
            Ok(Some((mut info, images))) => {
                let old = infos.get(key).map(|i| i.background.clone()).unwrap_or_default();
                info.background = if !old.is_empty() && covers.join(&old).is_file() {
                    old
                } else {
                    images
                        .iter()
                        .take(2)
                        .find_map(|url| {
                            sleep_ms(gap_ms.min(300));
                            save_image(f, url, "", covers, &format!("{key}_bg"), BACKGROUND_MAX_MB).ok()
                        })
                        .unwrap_or_default()
                };
                info.at = now_text();
                infos.insert(key.clone(), info);
                r.got += 1;
            }
        }
        errors = 0;
        if (r.got + r.missing) % SAVE_EVERY == 0 {
            save_work_infos(covers, &infos)?;
        }
        progress(n + 1);
    }
    if r.got + r.missing > 0 {
        save_work_infos(covers, &infos)?;
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{Fetched, StoreCover};
    use crate::testutil::temp_dir;
    use std::cell::RefCell;

    const HOUSE: &str = r#"[{"workno":"RJ01000001","maker_name":" 架空サークル ","regist_date":"2026-12-01 16:00:00",
        "genres":[{"name":"探索"},{"name":"パズル"},{"name":"探索"},{"name":null}],"intro_s":"架空の館を\r\n歩く話",
        "series_name":"架空の館シリーズ","rate_average_star":45,"age_category":3,"work_type_string":"ロールプレイング",
        "image_samples":[{"url":"//evil.example/0.jpg"},{"url":"//img.dlsite.jp/1.jpg"},{"url":"//img.dlsite.jp/2.jpg"}]}]"#;

    #[test]
    fn reads_the_answer() {
        let (i, images) = parse_product(HOUSE).unwrap().unwrap();
        assert_eq!((i.maker.as_str(), i.released.as_str()), ("架空サークル", "2026-12-01"));
        assert_eq!(i.genres, ["探索", "パズル"]);
        assert_eq!(i.intro, "架空の館を\n歩く話");
        assert_eq!(
            (i.series.as_str(), i.score, i.age.as_str(), i.kind.as_str()),
            ("架空の館シリーズ", 90, "18禁", "ロールプレイング")
        );
        assert_eq!(images, ["https://img.dlsite.jp/1.jpg", "https://img.dlsite.jp/2.jpg"]);
        // 欄がない・null でも読む（見本の画像のない作品は null）
        let (i, images) = parse_product(
            r#"[{"regist_date":"近日","genres":null,"image_samples":null,"series_name":null,"rate_average_star":null,"age_category":9}]"#,
        )
        .unwrap()
        .unwrap();
        let empty = WorkInfo {
            fields: FIELDS,
            ..WorkInfo::default()
        };
        assert_eq!((i, images.len()), (empty, 0));
        assert!(parse_product("[]").unwrap().is_none());
        for bad in ["{}", "[1]", "null", "<html>"] {
            assert!(parse_product(bad).is_err(), "{bad}");
        }
    }

    /// RJ01000001 はある、RJ01000002 はない、RJ01000003 は見本の画像が取れない、ほかはつながらない
    #[derive(Default)]
    struct Test {
        asked: RefCell<Vec<String>>,
    }

    impl CoverFetch for Test {
        fn text(&self, url: &str) -> Result<String, String> {
            let code = url.strip_prefix(DLSITE_PRODUCT_URL).unwrap().to_string();
            self.asked.borrow_mut().push(code.clone());
            match code.as_str() {
                "RJ01000001" => Ok(HOUSE.into()),
                "RJ01000002" => Ok("[]".into()),
                "RJ01000003" => Ok(HOUSE.replace("img.dlsite.jp/", "img.dlsite.jp/gone")),
                _ => Err("つながりません".into()),
            }
        }
        fn bytes(&self, url: &str, _: &str) -> Result<Fetched, String> {
            // 1 枚目は画像でない
            if url.contains("gone") {
                return Err("ありません".into());
            }
            Ok(Fetched {
                bytes: vec![1, 2, 3],
                content_type: if url.ends_with("/1.jpg") { "text/html" } else { "image/jpeg" }.into(),
            })
        }
        fn store(&self, _: &str) -> Result<StoreCover, String> {
            unreachable!("お店の作品は、まだ取らない")
        }
    }

    fn codes(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn remembers_what_was_taken() {
        let d = temp_dir("work-info");
        let f = Test::default();
        let list = codes(&["rj01000001", "RJ01000001", "RJ01000002", "RJ01000003", "RJ01000004", "Steam 1", ""]);
        let r = update_work_infos(&list, &d, &f, 0, None).unwrap();
        assert_eq!((r.got, r.missing, r.failed, r.error.as_str()), (2, 1, 1, "つながりません"));
        let infos = read_work_infos(&d).unwrap();
        assert_eq!(infos.len(), 3);
        // 背景は、取れた 2 枚目
        assert_eq!(infos["RJ01000001"].background, "RJ01000001_bg.jpg");
        assert!(d.join("RJ01000001_bg.jpg").is_file());
        assert!(infos["RJ01000002"].missing);
        // 背景が取れなくても、文字は残す
        assert_eq!(
            (infos["RJ01000003"].maker.as_str(), infos["RJ01000003"].background.as_str()),
            ("架空サークル", "")
        );

        // 2 回目は、取れなかったものだけ尋ねる
        f.asked.borrow_mut().clear();
        let r = update_work_infos(&list, &d, &f, 0, None).unwrap();
        assert_eq!((r.got, r.missing, r.failed), (0, 0, 1));
        assert_eq!(*f.asked.borrow(), ["RJ01000004"]);
    }

    #[test]
    fn takes_again_what_an_older_version_took() {
        let d = temp_dir("work-info-fields");
        std::fs::write(
            info_path(&d),
            r#"{"RJ01000001":{"maker":"前の名前","background":"RJ01000001_bg.png","at":"x"},
                "RJ01000002":{"maker":"お店からなくなった","at":"x"},
                "RJ01000004":{"maker":"つながらない","at":"x"},"RJ01000005":{"missing":true,"at":"x"}}"#,
        )
        .unwrap();
        std::fs::write(d.join("RJ01000001_bg.png"), "x").unwrap();
        let f = Test::default();
        let list = codes(&["RJ01000001", "RJ01000002", "RJ01000004", "RJ01000005"]);
        let r = update_work_infos(&list, &d, &f, 0, None).unwrap();
        assert_eq!((r.got, r.missing, r.failed), (1, 1, 1));
        let infos = read_work_infos(&d).unwrap();
        let house = &infos["RJ01000001"];
        assert_eq!((house.maker.as_str(), house.score), ("架空サークル", 90));
        // 背景は取り直さない
        assert_eq!(house.background, "RJ01000001_bg.png");
        assert!(!d.join("RJ01000001_bg.jpg").exists());
        // もうない作品・つながらない作品は、前の中身のまま
        assert_eq!(
            (infos["RJ01000002"].maker.as_str(), infos["RJ01000002"].missing),
            ("お店からなくなった", false)
        );
        assert_eq!(infos["RJ01000004"].maker, "つながらない");
        // 次は、つながらなかったものだけ
        f.asked.borrow_mut().clear();
        update_work_infos(&list, &d, &f, 0, None).unwrap();
        assert_eq!(*f.asked.borrow(), ["RJ01000004"]);
    }

    #[test]
    fn gives_up_when_it_cannot_connect() {
        let d = temp_dir("work-info-offline");
        let f = Test::default();
        let r = update_work_infos(
            &codes(&["RJ01000011", "RJ01000012", "RJ01000013", "RJ01000014", "RJ01000015"]),
            &d,
            &f,
            0,
            None,
        )
        .unwrap();
        assert_eq!((r.got, r.missing, r.failed), (0, 0, 5));
        assert_eq!(f.asked.borrow().len(), GIVE_UP_AFTER);
        assert!(!info_path(&d).exists());
    }

    /// 本物の DLsite から、番号 1 つの答えを読めるか。ふだんは回さない（LUDIFOLIO_TEST_CODE=番号 cargo test real_product -- --ignored）
    #[test]
    #[ignore]
    fn real_product() {
        let code = std::env::var("LUDIFOLIO_TEST_CODE").expect("LUDIFOLIO_TEST_CODE に番号を入れてください");
        let d = temp_dir("work-info-real");
        let r = update_work_infos(&[code], &d, &crate::covers::NetFetch, 0, None).unwrap();
        assert_eq!((r.got, r.failed), (1, 0), "{}", r.error);
        let info = read_work_infos(&d).unwrap().into_values().next().unwrap();
        assert!(!info.age.is_empty() && !info.kind.is_empty());
        assert!(!info.maker.is_empty() && !info.released.is_empty() && d.join(&info.background).is_file());
    }
}
