// 画面の共通の部品（見出し・区切り・帯・札・押せる行など）。
// 文字の大きさは、画面の見出し 22・区切りの見出し 16・本文 14・補助 12 の 4 つだけにする

use gpui_kit::assets::{Assets, IconName, icon_assets};
use gpui_kit::component::{Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::borrow::Cow;

// 部品（gpui-component）が使うアイコンのほかに、この画面で使うもの（全部を入れると exe が大きくなる）
icon_assets!(ExtraIcons, [ArrowLeftRight, Bookmark, Files, FolderPen, LayoutGrid, Library, List]);

/// アイコン（Lucide）の置き場
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ExtraIcons.load(path)? {
            Some(b) => Ok(Some(b)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out = Assets.list(path)?;
        out.extend(ExtraIcons.list(path)?);
        Ok(out)
    }
}

pub fn text() -> Rgba {
    rgb(0x1f2328)
}

/// 補助の文字
pub fn faint_color() -> Rgba {
    rgb(0x656d76)
}

/// 帯・欄・指している行の背景
pub fn subtle() -> Rgba {
    rgb(0xf6f8fa)
}

/// 選んでいる行・開いている画面の背景
pub fn selected() -> Rgba {
    rgb(0xe9edf1)
}

/// 区切りの線
pub fn line() -> Rgba {
    rgb(0xe3e6eb)
}

/// 欄の枠・表の頭の線
pub fn border() -> Rgba {
    rgb(0xd0d7de)
}

pub fn error_color() -> Rgba {
    rgb(0xcf222e)
}

// 札の色（知らせ・気をつけること）
fn accent() -> Rgba {
    rgb(0x1d4ed8)
}
fn accent_soft() -> Rgba {
    rgb(0xeaf1fe)
}
pub fn warn() -> Rgba {
    rgb(0x92400e)
}
fn warn_soft() -> Rgba {
    rgb(0xfdf3e2)
}

/// 見出しと、その横の小さな説明
pub fn page_head(title: impl Into<SharedString>, meta: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap_3()
        .child(
            div()
                .flex_none()
                .text_size(px(22.))
                .font_weight(FontWeight::BOLD)
                .child(title.into()),
        )
        .child(div().text_color(faint_color()).child(meta.into()))
}

/// 見出しつきの区切り（上に線を引くだけで、枠では囲まない）
pub fn section(title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .pt_4()
        .pb_2()
        .border_t_1()
        .border_color(line())
        .child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).child(title.into()))
}

/// 一覧の上や下に開く欄（背景だけで分ける）
pub fn panel() -> Div {
    div().flex().flex_col().gap_2().p_3().rounded_md().bg(subtle())
}

/// 欄（panel）の題
pub fn panel_title(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(text.into())
}

pub fn help(text: impl Into<SharedString>) -> Div {
    div().text_color(faint_color()).child(text.into())
}

pub fn faint(text: impl Into<SharedString>) -> Div {
    div().text_color(faint_color()).text_size(px(12.)).child(text.into())
}

pub fn error_text(text: String) -> Div {
    div().text_color(error_color()).child(text)
}

/// ボタンを横に並べる（入りきらなければ折り返す）
pub fn buttons() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}

/// 保存した・失敗した、の知らせ。色を付けるのは失敗だけ
pub fn status_line(text: String, ok: bool) -> Div {
    div()
        .flex_none()
        .px_3()
        .py_2()
        .rounded_md()
        .map(|d| {
            if ok {
                d.bg(subtle())
            } else {
                d.border_1().border_color(error_color()).text_color(error_color())
            }
        })
        .child(text)
}

/// 画面の上の帯。色を付けるのは、気をつけること（warn）だけ
pub fn notice(body: impl Into<SharedString>, warn_kind: bool) -> Div {
    div()
        .flex_none()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(if warn_kind { warn_soft() } else { subtle() })
        .text_color(if warn_kind { warn() } else { text() })
        .child(body.into())
}

/// 確かめる欄。見出し（空なら出さない）と文。ボタンは呼ぶ側で足す
pub fn confirm_box(title: impl Into<SharedString>, lines: &[String]) -> Div {
    let title: SharedString = title.into();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(border())
        .bg(rgb(0xffffff))
        .when(!title.is_empty(), |d| {
            d.child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).child(title))
        })
        .children(lines.iter().map(|t| div().child(t.clone())))
}

/// 画面の下に出したままにする帯（選んだ数とボタンなど）
pub fn dock() -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .pt_3()
        .border_t_1()
        .border_color(border())
}

/// 欄の小さな見出し
pub fn label(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(text.into())
}

/// 表の頭（列の名前は呼ぶ側で足す）
pub fn table_head() -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(border())
        .text_size(px(12.))
        .text_color(faint_color())
}

fn tag(text: impl Into<SharedString>, bg: Rgba, fg: Rgba) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded_sm()
        .text_size(px(12.))
        .whitespace_nowrap()
        .bg(bg)
        .text_color(fg)
        .child(text.into())
}

/// 札：確かめてほしいこと・うまくいっていないこと。
/// 札はこの 2 つだけで、ふつうの状態（最新・持っている・変えられる など）は文字で出す
pub fn warn_tag(text: impl Into<SharedString>) -> Div {
    tag(text, warn_soft(), warn())
}

/// 札：することがあるもの（新しい版がある など）
pub fn todo_tag(text: impl Into<SharedString>) -> Div {
    tag(text, accent_soft(), accent())
}

/// 全体を押せる行（指すと色が変わる。Tab で移って Enter でも押せる）
pub fn click_row(id: impl Into<ElementId>, is_selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .tab_index(0)
        .map(|d| {
            if is_selected {
                d.bg(selected())
            } else {
                d.hover(|s| s.bg(subtle()))
            }
        })
        .focus_visible(|s| s.border_color(text()))
}

/// 押せる行の中のボタンの置き場。ここを押しても、行は押したことにしない
pub fn row_buttons(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .cursor_default()
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// 行を開いているか・閉じているか
pub fn chevron(open: bool) -> Icon {
    Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight })
        .xsmall()
        .text_color(faint_color())
}
