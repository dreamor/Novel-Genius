//! Novel-Genius mac port probe: minimal GPUI text-rendering sanity check.
use gpui::{App, Context, Render, Window, WindowOptions, div, prelude::*, px, rgb};
use gpui_platform::application;

struct Hello;

impl Render for Hello {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(0xffffff))
            .size_full()
            .p(px(20.))
            .child(div().text_size(px(28.)).child("Hello 你好世界 GPUI 0123"))
            .child(
                div()
                    .mt(px(12.))
                    .text_size(px(16.))
                    .font_family("PingFang SC")
                    .child("PingFang SC: 中文小说文本渲染测试"),
            )
            .child(
                div()
                    .mt(px(12.))
                    .text_size(px(16.))
                    .font_family("Microsoft YaHei")
                    .child("Microsoft YaHei (missing on mac): 字体回退测试"),
            )
    }
}

fn main() {
    application().run(|cx: &mut App| {
        cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| Hello))
            .unwrap();
        cx.activate(true);
    });
}