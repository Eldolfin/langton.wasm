use wasm_bindgen::prelude::*;
use web_sys::Document;

#[wasm_bindgen]
extern "C" {
    // Direct binding to the global `window`, instead of `web_sys::window()`
    // which probes `globalThis`/`self`/`window`/`global` and costs ~1KB of JS glue.
    #[wasm_bindgen(thread_local_v2, js_name = window)]
    static WINDOW: web_sys::Window;
}

const HTML_ID_CANVAS_PARENT: &str = "langtonrs-canvas-parent";
pub const HTML_ID_CANVAS: &str = "langtonrs-canvas";

pub fn get_canvas_parent() -> Option<web_sys::HtmlElement> {
    let document = window().document()?;
    let body = document.body().unwrap_throw();
    let parent_el = match document.get_element_by_id(HTML_ID_CANVAS_PARENT) {
        Some(parent) => parent,
        None => {
            let new_parent = document.create_element("div").unwrap_throw();
            new_parent.set_id(HTML_ID_CANVAS_PARENT);
            body.prepend_with_node_1(&new_parent).unwrap_throw();
            new_parent
        }
    };
    Some(parent_el.dyn_into().unwrap_throw())
}

pub fn window() -> web_sys::Window {
    WINDOW.with(web_sys::Window::clone)
}

pub fn document() -> Document {
    window()
        .document()
        .expect_throw("should have a document on window")
}

#[cfg(feature = "url")]
pub fn url() -> url::Url {
    document().url().unwrap().parse().unwrap()
}

#[macro_export]
macro_rules! console_log {
    // Note that this is using the `log` function imported above during
    // `bare_bones`
    ($($t:tt)*) => (log!("{}", &format_args!($($t)*).to_string()))
}
