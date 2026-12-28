// Ludifolio 自身の新しい版の知らせ（version_check::status・act → data\update-check.json）。
// GitHub には尋ねない（尋ねるのは画面。ここでは結果を Record で渡す）

mod common;
use common::*;
use ludifolio_app::version_check::{self, Action, View};
use serde_json::Value;

fn act(srv: &Srv, a: Action) -> View {
    srv.write(|app| version_check::act(app, &a))
}

fn status(srv: &Srv) -> View {
    srv.read(version_check::status)
}

fn record(version: Option<&str>, url: Option<&str>, error: Option<&str>) -> Action {
    Action::Record {
        version: version.map(str::to_string),
        url: url.map(str::to_string),
        error: error.map(str::to_string),
    }
}

fn state(srv: &Srv) -> Value {
    serde_json::from_str(&srv.read_data("update-check.json")).unwrap()
}

const PAGE: &str = "https://github.com/Hoyomaru/ludifolio/releases/tag/v99.0.0";

#[test]
fn ask_allow_record_dismiss() {
    let t = temp_dir("version-check");
    let srv = Srv::start(&t.join("data"), |_| {});

    // It: 初めては尋ねる。前の版の記録がないので「更新しました」は出さず、今の版を覚える
    let v = status(&srv);
    assert_eq!(v.current, VERSION);
    assert!(v.ask);
    assert!(!v.due);
    assert_eq!(v.updated, None);
    assert_eq!(state(&srv)["lastRun"], VERSION);

    // It: 確かめてよいと答えると、確かめに行く時になる
    let v = act(&srv, Action::Allow);
    assert!(!v.ask);
    assert!(v.due);

    // It: 画面が尋ねた結果（新しい版）を書くと、帯に出す新しい版になり、7 日は確かめに行かない
    let v = act(&srv, record(Some("v99.0.0"), Some(PAGE), None));
    assert_eq!(v.newer.as_deref(), Some("99.0.0"));
    assert_eq!(v.newer_url.as_deref(), Some(PAGE));
    assert!(!v.due);
    assert!(v.last_check.is_some());

    // It: github.com でないページは使わない
    let v = act(&srv, record(Some("99.0.0"), Some("https://evil.invalid/"), None));
    assert_eq!(v.newer_url.as_deref(), Some(PAGE));

    // It: 閉じると、その版はもう帯に出さない（最新は残る）
    let v = act(&srv, Action::Dismiss);
    assert_eq!(v.newer, None);
    assert_eq!(v.latest.as_deref(), Some("99.0.0"));

    // It: 尋ねられなかったときは、わけを残し、前の最新は消さない
    let v = act(&srv, record(None, None, Some("GitHub に尋ねられませんでした")));
    assert_eq!(v.last_error.as_deref(), Some("GitHub に尋ねられませんでした"));
    assert_eq!(v.latest.as_deref(), Some("99.0.0"));

    // It: 確かめないと答えると、確かめに行かない
    let v = act(&srv, Action::Deny);
    assert_eq!(v.allow, Some(false));
    assert!(!v.due);

    // It: 結果のない Record は断る
    assert_eq!(
        srv.refused(|app| version_check::act(app, &record(None, None, None))),
        "確かめた結果がありません"
    );
}

#[test]
fn record_from_fetch_result() {
    let t = temp_dir("version-check-fetch");
    let srv = Srv::start(&t.join("data"), |_| {});
    act(&srv, Action::Allow);

    // It: GitHub に尋ねた結果（fetch_latest の答え）を書く。GitHub の外の URL は使わず、Release のページにする
    let v = act(&srv, Action::record(Ok(("v99.0.0".into(), "https://example.com/".into()))));
    assert_eq!(v.newer.as_deref(), Some("99.0.0"));
    assert_eq!(v.newer_url.as_deref(), Some(version_check::release_page("99.0.0").as_str()));
    let v = act(&srv, Action::record(Err("つながりません".into())));
    assert_eq!(v.last_error.as_deref(), Some("つながりません"));

    // It: 版として読めない版だけの Record は断る
    assert_eq!(
        srv.refused(|app| version_check::act(app, &record(Some("版ではない"), None, None))),
        "確かめた結果がありません"
    );
}

#[test]
fn updated_once_after_version_up() {
    let t = temp_dir("version-check-up");
    let data = t.join("data");
    // 前に動いたのが古い版
    write(&data.join("update-check.json"), r#"{ "allow": false, "lastRun": "0.0.1" }"#);
    let srv = Srv::start(&data, |_| {});

    // It: 版が上がっていたら「更新しました」を出す
    assert_eq!(status(&srv).updated.as_deref(), Some(VERSION));
    // It: 見たら、もう出さない
    assert_eq!(act(&srv, Action::Seen).updated, None);
    assert_eq!(status(&srv).updated, None);
}

#[test]
fn broken_state_file_is_kept_aside() {
    let t = temp_dir("version-check-broken");
    let data = t.join("data");
    write(&data.join("update-check.json"), "{ 壊れた");
    let srv = Srv::start(&data, |_| {});

    // It: 壊れていたら横に写して、空から（尋ねる所から）続ける
    assert!(status(&srv).ask);
    let copies = std::fs::read_dir(&data)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("update-check.broken-"))
        .count();
    assert_eq!(copies, 1);
}
