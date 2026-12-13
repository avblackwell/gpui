//! Files in the browser build, which has no file system: Open reads a `.qml` file the
//! user picks with the browser's file picker, Save downloads the file, and the file being
//! edited is kept in the browser's local storage so a reload or a closed tab loses nothing.
//!
//! A document opened or saved here has a bare file name as its path, such as `login.qml`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, AppContext as _, AsyncWindowContext, Entity};
use scene::{SceneDocument, FILE_EXTENSION};
use wasm_bindgen::{closure::Closure, JsCast as _, JsValue};

use crate::document::Document;

/// Where the file being edited is kept between visits.
const STORAGE_KEY: &str = "design-studio.autosave";

/// How long after an edit the file is written to local storage.
const AUTOSAVE_DELAY: Duration = Duration::from_millis(1500);

/// The file name a save downloads: the document's own, else its root item's name.
fn file_name(doc: &Document) -> String {
    match doc.path() {
        Some(_) => doc.display_name(),
        None => {
            let root = doc.scene().root();
            let name = &doc.scene().item(root).expect("root exists").name;
            format!("{name}.{FILE_EXTENSION}")
        }
    }
}

/// Downloads the document as a `.qml` file. Resolves to whether it was saved.
pub async fn save(document: Entity<Document>, cx: &mut AsyncWindowContext) -> bool {
    let (name, text, position) = document.update(cx, |doc, cx| {
        let name = file_name(doc);
        let (text, position) = doc.serialize(cx);
        (name, text, position)
    });
    match download(&name, &text) {
        Ok(()) => {
            store(&name, &text);
            document.update(cx, |doc, cx| {
                doc.mark_saved(PathBuf::from(name), position, cx)
            });
            true
        }
        Err(err) => {
            document.update(cx, |doc, cx| {
                doc.report_error(format!("Could not download {name}: {err}"), cx)
            });
            false
        }
    }
}

/// Asks for a `.qml` file with the browser's file picker and opens it.
pub async fn open(document: Entity<Document>, cx: &mut AsyncWindowContext) {
    let picked = match pick_file().await {
        Ok(Some(picked)) => picked,
        Ok(None) => return,
        Err(err) => {
            document.update(cx, |doc, cx| {
                doc.report_error(format!("Could not open the file: {err}"), cx)
            });
            return;
        }
    };
    let (name, text) = picked;
    document.update(cx, |doc, cx| open_text(doc, name, &text, cx));
}

fn open_text(doc: &mut Document, name: String, text: &str, cx: &mut gpui::Context<Document>) {
    let types = std::sync::Arc::new(scene::TypeRegistry::builtin());
    match SceneDocument::from_qml_with_types(text, types) {
        Ok(loaded) => {
            let path = PathBuf::from(&name);
            doc.set_load_warnings(path.clone(), loaded.warnings.clone());
            doc.open_scene(loaded.document, Some(path), cx);
            if !loaded.warnings.is_empty() {
                doc.report_error(loaded.warnings.join(" "), cx);
            }
        }
        Err(err) => doc.report_error(format!("Could not open {name}: {err}"), cx),
    }
}

/// Reopens the file kept from the last visit, then keeps the file being edited in local
/// storage, written shortly after each change.
pub fn restore_and_autosave(document: Entity<Document>, cx: &mut App) {
    if let Some((name, text)) = stored() {
        document.update(cx, |doc, cx| open_text(doc, name, &text, cx));
    }
    let pending = Rc::new(Cell::new(false));
    cx.observe(&document, move |document, cx| {
        if pending.replace(true) {
            return;
        }
        let pending = pending.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            pending.set(false);
            document.read_with(cx, |doc, _| {
                // Reads the scene as it is: a drag in progress is not ended.
                store(&file_name(doc), &doc.scene().to_qml());
            });
        })
        .detach();
    })
    .detach();
}

fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn store(name: &str, text: &str) {
    let value = serde_json::json!({ "name": name, "text": text }).to_string();
    if let Some(storage) = local_storage() {
        if let Err(err) = storage.set_item(STORAGE_KEY, &value) {
            log::warn!("Could not keep the file in browser storage: {err:?}");
        }
    }
}

fn stored() -> Option<(String, String)> {
    let value = local_storage()?.get_item(STORAGE_KEY).ok().flatten()?;
    let value: serde_json::Value = serde_json::from_str(&value).ok()?;
    Some((
        value["name"].as_str()?.to_string(),
        value["text"].as_str()?.to_string(),
    ))
}

fn js_error(value: JsValue) -> String {
    value
        .as_string()
        .or_else(|| value.dyn_ref::<js_sys::Error>().map(|e| e.message().into()))
        .unwrap_or_else(|| format!("{value:?}"))
}

/// Offers `text` as a download named `name`.
fn download(name: &str, text: &str) -> Result<(), String> {
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or("no page")?;
    let parts = js_sys::Array::of1(&JsValue::from_str(text));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("text/plain;charset=utf-8");
    let blob =
        web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).map_err(js_error)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(js_error)?;
    let link: web_sys::HtmlAnchorElement = document
        .create_element("a")
        .map_err(js_error)?
        .dyn_into()
        .map_err(|_| "not a link")?;
    link.set_href(&url);
    link.set_download(name);
    link.click();
    web_sys::Url::revoke_object_url(&url).map_err(js_error)?;
    Ok(())
}

/// Shows the browser's file picker for one `.qml` file. Resolves to its name and text,
/// or `None` if the picker was dismissed.
async fn pick_file() -> Result<Option<(String, String)>, String> {
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or("no page")?;
    let input: web_sys::HtmlInputElement = document
        .create_element("input")
        .map_err(js_error)?
        .dyn_into()
        .map_err(|_| "not an input")?;
    input.set_type("file");
    input.set_accept(".qml");

    let (sender, receiver) = futures::channel::oneshot::channel::<bool>();
    let sender = Rc::new(Cell::new(Some(sender)));
    let on_change = {
        let sender = sender.clone();
        Closure::<dyn FnMut()>::new(move || {
            if let Some(sender) = sender.take() {
                let _ = sender.send(true);
            }
        })
    };
    let on_cancel = Closure::<dyn FnMut()>::new(move || {
        if let Some(sender) = sender.take() {
            let _ = sender.send(false);
        }
    });
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    input
        .add_event_listener_with_callback("cancel", on_cancel.as_ref().unchecked_ref())
        .map_err(js_error)?;
    input.click();
    let chosen = receiver.await.unwrap_or(false);
    drop((on_change, on_cancel));
    if !chosen {
        return Ok(None);
    }
    let Some(file) = input.files().and_then(|files| files.get(0)) else {
        return Ok(None);
    };
    let text = wasm_bindgen_futures::JsFuture::from(file.text())
        .await
        .map_err(js_error)?
        .as_string()
        .ok_or("the file is not text")?;
    Ok(Some((file.name(), text)))
}
