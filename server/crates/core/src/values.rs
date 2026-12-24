// JSON の値を PowerShell と同じように読む部品（真偽の見方・文字にする形・大文字小文字を区別しない項目名）と、
// 要求の値を型どおりに読むもの（owned-web-core.ps1 の ConvertTo-StrictInt・ConvertTo-StrictBool）

use crate::error::ApiError;
use serde_json::{Map, Value};

/// PowerShell の if ($x) の見方：null・false・0・空の文字・空の並びは偽。並びが 1 つだけなら、その中身で決まる
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => match a.len() {
            0 => false,
            1 => truthy(&a[0]),
            _ => true,
        },
        Value::Object(_) => true,
    }
}

/// PowerShell の [string]$x（null は空。真偽は True・False。並びは空白でつなぐ）
pub fn ps_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(ps_string).collect::<Vec<_>>().join(" "),
        Value::Object(_) => "System.Management.Automation.PSCustomObject".into(),
    }
}

/// 項目を名前で引く（PowerShell と同じく大文字小文字を区別しない）
pub fn get_ci<'a>(o: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    o.get(name)
        .or_else(|| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v))
}

/// 項目を名前で引いて書き換える（大文字小文字を区別しない）
pub fn get_ci_mut<'a>(o: &'a mut Map<String, Value>, name: &str) -> Option<&'a mut Value> {
    let key = if o.contains_key(name) {
        name.to_string()
    } else {
        o.keys().find(|k| k.eq_ignore_ascii_case(name))?.clone()
    };
    o.get_mut(&key)
}

/// 項目を外す（大文字小文字を区別しない。PSObject.Properties.Remove と同じ。ほかの項目の順は変えない）
pub fn remove_ci(o: &mut Map<String, Value>, name: &str) {
    let keys: Vec<String> = o.keys().filter(|k| k.eq_ignore_ascii_case(name)).cloned().collect();
    for k in keys {
        o.shift_remove(&k);
    }
}

/// 項目を書く。同じ名前（大文字小文字を区別しない）があればその場所の値を変え、なければ後ろに足す
pub fn set_ci(o: &mut Map<String, Value>, name: &str, value: Value) {
    let key = o.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned();
    o.insert(key.unwrap_or_else(|| name.to_string()), value);
}

/// 値を文字の並びとして読む（@($x | ForEach-Object …) のように、並びでなければ 1 つの並びとみなす）
pub fn items(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        other => vec![other],
    }
}

/// 真偽。JSON の true・false だけ。ないとき（null）は default（None なら断る）
pub fn strict_bool(v: Option<&Value>, name: &str, default: Option<bool>) -> Result<bool, ApiError> {
    match (v, default) {
        (Some(Value::Bool(b)), _) => Ok(*b),
        (None | Some(Value::Null), Some(d)) => Ok(d),
        _ => Err(ApiError::User(format!("送られた {name} が真偽（true / false）ではありません。"))),
    }
}

/// .NET の [IO.Path]::IsPathRooted：\ か / で始まる、または 2 文字目が :（C:\… や C:…）
pub fn is_path_rooted(p: &str) -> bool {
    let mut c = p.chars();
    matches!((c.next(), c.next()), (Some('\\' | '/'), _) | (Some(_), Some(':')))
}

/// OrdinalIgnoreCase で比べるための形（1 文字ずつ大文字に。2 文字以上になるもの ß などはそのまま）
pub fn fold_ordinal(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut u = c.to_uppercase();
            if u.len() == 1 { u.next().unwrap_or(c) } else { c }
        })
        .collect()
}

/// PowerShell 5.1 の Sort-Object と同じ並べ替え。powershell.exe は .NET 4.0 向けなので、Array.Sort は昔の
/// 安定でないクイックソート（DepthLimitedQuickSort）になる。比べて同じもの（長さが同じ、など）の並びもこれで決まる。
/// cmp は Sort-Object の比べ方（-Descending なら逆にしたもの）
pub fn ps_sort<T: Clone>(keys: &mut [T], cmp: &dyn Fn(&T, &T) -> std::cmp::Ordering) {
    if keys.len() >= 2 {
        quick_sort(keys, 0, keys.len() as isize - 1, cmp, 32);
    }
}

fn swap_if_greater<T>(k: &mut [T], cmp: &dyn Fn(&T, &T) -> std::cmp::Ordering, a: isize, b: isize) {
    if a != b && cmp(&k[a as usize], &k[b as usize]).is_gt() {
        k.swap(a as usize, b as usize);
    }
}

fn quick_sort<T: Clone>(k: &mut [T], mut left: isize, mut right: isize, cmp: &dyn Fn(&T, &T) -> std::cmp::Ordering, mut depth: i32) {
    loop {
        if depth == 0 {
            heap_sort(k, left, right, cmp);
            return;
        }
        let (mut i, mut j) = (left, right);
        let middle = i + ((j - i) >> 1);
        swap_if_greater(k, cmp, i, middle);
        swap_if_greater(k, cmp, i, j);
        swap_if_greater(k, cmp, middle, j);
        let x = k[middle as usize].clone();
        loop {
            while cmp(&k[i as usize], &x).is_lt() {
                i += 1;
            }
            while cmp(&x, &k[j as usize]).is_lt() {
                j -= 1;
            }
            if i > j {
                break;
            }
            if i < j {
                k.swap(i as usize, j as usize);
            }
            i += 1;
            j -= 1;
            if i > j {
                break;
            }
        }
        depth -= 1;
        if j - left <= right - i {
            if left < j {
                quick_sort(k, left, j, cmp, depth);
            }
            left = i;
        } else {
            if i < right {
                quick_sort(k, i, right, cmp, depth);
            }
            right = j;
        }
        if left >= right {
            return;
        }
    }
}

fn heap_sort<T: Clone>(k: &mut [T], lo: isize, hi: isize, cmp: &dyn Fn(&T, &T) -> std::cmp::Ordering) {
    let n = hi - lo + 1;
    let mut i = n / 2;
    while i >= 1 {
        down_heap(k, i, n, lo, cmp);
        i -= 1;
    }
    let mut i = n;
    while i > 1 {
        k.swap(lo as usize, (lo + i - 1) as usize);
        down_heap(k, 1, i - 1, lo, cmp);
        i -= 1;
    }
}

fn down_heap<T: Clone>(k: &mut [T], mut i: isize, n: isize, lo: isize, cmp: &dyn Fn(&T, &T) -> std::cmp::Ordering) {
    let d = k[(lo + i - 1) as usize].clone();
    while i <= n / 2 {
        let mut child = 2 * i;
        if child < n && cmp(&k[(lo + child - 1) as usize], &k[(lo + child) as usize]).is_lt() {
            child += 1;
        }
        if !cmp(&d, &k[(lo + child - 1) as usize]).is_lt() {
            break;
        }
        k[(lo + i - 1) as usize] = k[(lo + child - 1) as usize].clone();
        i = child;
    }
    k[(lo + i - 1) as usize] = d;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sort_like_powershell_51() {
        // powershell.exe の Sort-Object Length -Descending で、元の位置がどう並ぶか（Windows 11 の 5.1 で調べた）
        let order = |words: &[&str]| -> String {
            let mut v: Vec<(usize, usize)> = words.iter().enumerate().map(|(i, w)| (i, w.len())).collect();
            ps_sort(&mut v, &|a, b| b.1.cmp(&a.1));
            v.iter().map(|x| x.0.to_string()).collect::<Vec<_>>().join(",")
        };
        assert_eq!(order(&["qq", "ww", "e", "r", "tt", "yyy", "uuu"]), "5,6,4,0,1,3,2");
        assert_eq!(
            order(&[
                "Manual", "a", "b", "v1", "0ad", "77https", "www", "digiket", "com", "work", "show", "data", "ID", "itm0099"
            ]),
            "5,7,13,0,10,9,11,6,8,4,12,3,1,2"
        );
        assert_eq!(order(&["aa", "bb", "cc"]), "2,1,0");
        assert_eq!(order(&["aa", "bb", "cc", "d"]), "2,1,0,3");
        assert_eq!(order(&["aa", "bb", "c", "dd", "ee", "f", "gg"]), "3,4,6,0,1,2,5");
    }

    #[test]
    fn powershell_like() {
        assert!(!truthy(&json!(0)));
        assert!(!truthy(&json!([])));
        assert!(!truthy(&json!([""])));
        assert!(truthy(&json!(["", ""])));
        assert!(truthy(&json!("false")));
        assert_eq!(ps_string(&json!(true)), "True");
        assert_eq!(ps_string(&json!(3)), "3");
        let mut o = json!({ "Depth": 3, "x": 1 }).as_object().unwrap().clone();
        assert_eq!(get_ci(&o, "depth"), Some(&json!(3)));
        set_ci(&mut o, "depth", json!(4));
        set_ci(&mut o, "New", json!(1));
        assert_eq!(serde_json::to_string(&o).unwrap(), r#"{"Depth":4,"x":1,"New":1}"#);
    }

    #[test]
    fn strict() {
        assert!(strict_bool(Some(&json!("false")), "b", None).is_err());
        assert!(strict_bool(None, "b", Some(true)).unwrap());
        assert!(!strict_bool(Some(&json!(false)), "b", None).unwrap());
    }

    #[test]
    fn paths_and_case() {
        assert!(is_path_rooted(r"C:\架空"));
        assert!(is_path_rooted(r"\\server\x"));
        assert!(is_path_rooted("C:x"));
        assert!(!is_path_rooted(r"架空\x"));
        assert!(!is_path_rooted(r".\Bookmarks"));
        assert_eq!(fold_ordinal("abcß"), "ABCß");
    }
}
