//! The pieces the view model is made of: values the window shows ([`Slot`]), lists
//! ([`ModelRc`], [`VecModel`]), pictures ([`Image`]) and the window's actions ([`Callbacks`]).
//!
//! All of it lives on the main thread. Nothing here draws: once per change the app collects
//! the properties that differ from what the window last got and sends just those.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};

/// Text shown in the window.
pub type SharedString = String;

/// Property name (`"torrents"`, `"SettingsData.port"`) to its value as JSON.
pub type PropSet = BTreeMap<String, serde_json::Value>;

/// One property: its value, read and written from Rust; the window gets a copy when it changes.
#[derive(Default)]
pub struct Slot<T>(RefCell<T>);

impl<T: Clone + Serialize + DeserializeOwned> Slot<T> {
    pub fn set(&self, v: T) {
        *self.0.borrow_mut() = v;
    }

    pub fn get(&self) -> T {
        self.0.borrow().clone()
    }

    pub fn collect(&self, key: &str, out: &mut PropSet) {
        match serde_json::to_value(&*self.0.borrow()) {
            Ok(v) => {
                out.insert(key.to_owned(), v);
            }
            Err(e) => tracing::warn!("view property {key}: {e}"),
        }
    }

    /// A value the window changed (two-way properties: text fields, toggles).
    pub fn apply(&self, value: serde_json::Value) -> bool {
        match serde_json::from_value(value) {
            Ok(v) => {
                self.set(v);
                true
            }
            Err(_) => false,
        }
    }
}

/// A list the window shows. Read row by row, so a list can be made on demand (`TreeModel`).
pub trait Model {
    type Data;
    fn row_count(&self) -> usize;
    fn row_data(&self, row: usize) -> Option<Self::Data>;
    fn set_row_data(&self, _row: usize, _data: Self::Data) {}
}

pub struct ModelIter<'a, T> {
    model: &'a dyn Model<Data = T>,
    row: usize,
}

impl<T> Iterator for ModelIter<'_, T> {
    type Item = T;
    fn next(&mut self) -> Option<T> {
        let r = self.model.row_data(self.row)?;
        self.row += 1;
        Some(r)
    }
}

/// A list held in memory.
pub struct VecModel<T>(RefCell<Vec<T>>);

impl<T> Default for VecModel<T> {
    fn default() -> Self {
        Self(RefCell::new(Vec::new()))
    }
}

impl<T> From<Vec<T>> for VecModel<T> {
    fn from(v: Vec<T>) -> Self {
        Self(RefCell::new(v))
    }
}

impl<T: Clone> VecModel<T> {
    pub fn push(&self, v: T) {
        self.0.borrow_mut().push(v);
    }

    pub fn remove(&self, i: usize) -> T {
        self.0.borrow_mut().remove(i)
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

impl<T: Clone> Model for VecModel<T> {
    type Data = T;
    fn row_count(&self) -> usize {
        self.0.borrow().len()
    }
    fn row_data(&self, row: usize) -> Option<T> {
        self.0.borrow().get(row).cloned()
    }
    fn set_row_data(&self, row: usize, data: T) {
        if let Some(r) = self.0.borrow_mut().get_mut(row) {
            *r = data;
        }
    }
}

/// A shared handle to a list, as a property holds it.
pub struct ModelRc<T>(Rc<dyn Model<Data = T>>);

impl<T> Clone for ModelRc<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Clone + 'static> Default for ModelRc<T> {
    fn default() -> Self {
        Self(Rc::new(VecModel::<T>::default()))
    }
}

impl<T: Clone + 'static> ModelRc<T> {
    pub fn new(model: impl Model<Data = T> + 'static) -> Self {
        Self(Rc::new(model))
    }

    pub fn iter(&self) -> ModelIter<'_, T> {
        ModelIter {
            model: &*self.0,
            row: 0,
        }
    }
}

impl<T: Clone + 'static, M: Model<Data = T> + 'static> From<Rc<M>> for ModelRc<T> {
    fn from(m: Rc<M>) -> Self {
        Self(m)
    }
}

impl<T: Clone + 'static> From<Vec<T>> for ModelRc<T> {
    fn from(v: Vec<T>) -> Self {
        Self::new(VecModel::from(v))
    }
}

impl<T: Clone + 'static> From<&[T]> for ModelRc<T> {
    fn from(v: &[T]) -> Self {
        Self::new(VecModel::from(v.to_vec()))
    }
}

impl<T: Clone + PartialEq + 'static> PartialEq for ModelRc<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.iter().eq(other.iter())
    }
}

impl<T: Clone + std::fmt::Debug + 'static> std::fmt::Debug for ModelRc<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<T: Clone + Serialize + 'static> Serialize for ModelRc<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}

impl<'de, T: Clone + Deserialize<'de> + 'static> Deserialize<'de> for ModelRc<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Vec::<T>::deserialize(d)?.into())
    }
}

/// A picture for the window, kept as a `data:` URL (PNG or SVG).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image(Option<Rc<str>>, ImageSize);

/// A picture's size in pixels (0 × 0 for one read from a file).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}

/// Pixels as RGBA bytes, for [`Image::from_rgba8`].
pub struct SharedPixelBuffer {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

impl SharedPixelBuffer {
    pub fn clone_from_slice(rgba: &[u8], width: u32, height: u32) -> Self {
        Self {
            rgba: rgba.to_vec(),
            width,
            height,
        }
    }
}

impl Image {
    pub fn from_rgba8(buf: SharedPixelBuffer) -> Self {
        let mut png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, buf.width, buf.height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let written = enc
                .write_header()
                .and_then(|mut w| w.write_image_data(&buf.rgba));
            if let Err(e) = written {
                tracing::warn!("image: {e}");
                return Self::default();
            }
        }
        Self(
            Self::from_bytes("image/png", &png).0,
            ImageSize {
                width: buf.width,
                height: buf.height,
            },
        )
    }

    pub fn from_bytes(mime: &str, bytes: &[u8]) -> Self {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        Self(
            Some(format!("data:{mime};base64,{b64}").into()),
            ImageSize::default(),
        )
    }

    #[cfg(test)]
    pub fn size(&self) -> ImageSize {
        self.1
    }

    pub fn load_from_path(path: &std::path::Path) -> Result<Self, std::io::Error> {
        let bytes = std::fs::read(path)?;
        let mime = match path.extension().and_then(|e| e.to_str()) {
            Some("svg") => "image/svg+xml",
            _ => "image/png",
        };
        Ok(Self::from_bytes(mime, &bytes))
    }
}

impl Serialize for Image {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.0.as_deref().unwrap_or(""))
    }
}

impl<'de> Deserialize<'de> for Image {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(Self(
            (!s.is_empty()).then(|| s.into()),
            ImageSize::default(),
        ))
    }
}

/// A colour as the window gets it: `#rrggbbaa`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color(pub u32);

impl Color {
    pub fn from_rgb_u8(r: u8, g: u8, b: u8) -> Self {
        Self(0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let a = self.0 >> 24;
        s.serialize_str(&format!("#{:06x}{a:02x}", self.0 & 0xFF_FFFF))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let v = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0);
        Ok(Self(if s.len() > 7 {
            (v & 0xFF) << 24 | v >> 8
        } else {
            0xFF00_0000 | v
        }))
    }
}

type Handler = Rc<dyn Fn(serde_json::Value) -> Result<serde_json::Value, String>>;

/// The window's actions ("pause-selected", "SettingsData.commit"), set up by the app.
#[derive(Default)]
pub struct Callbacks(RefCell<HashMap<&'static str, Handler>>);

impl Callbacks {
    pub fn register(
        &self,
        name: &'static str,
        f: impl Fn(serde_json::Value) -> Result<serde_json::Value, String> + 'static,
    ) {
        self.0.borrow_mut().insert(name, Rc::new(f));
    }

    /// The window asked for an action: its arguments come as a JSON array.
    /// An action without arguments comes as `[]`, which reads as `()` only once it is `null`.
    pub fn call(&self, name: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
        let args = match args {
            serde_json::Value::Array(a) if a.is_empty() => serde_json::Value::Null,
            other => other,
        };
        let f = self.0.borrow().get(name).cloned();
        match f {
            Some(f) => f(args),
            None => Err(format!("no action {name}")),
        }
    }

    /// Rust running an action itself, as if the window had asked.
    pub fn call_typed<A: Serialize, R: DeserializeOwned + Default>(
        &self,
        name: &str,
        args: A,
    ) -> R {
        let args = serde_json::to_value(args).unwrap_or_default();
        match self.call(name, args) {
            Ok(v) => serde_json::from_value(v).unwrap_or_default(),
            Err(e) => {
                tracing::warn!("{e}");
                R::default()
            }
        }
    }
}

/// `ui.global::<SettingsData>()`.
pub trait Global<'a> {
    fn get(view: &'a super::View) -> Self;
}

/// Text with some words marked (search hits), as Markdown.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StyledText {
    pub markdown: String,
}

impl StyledText {
    pub fn from_markdown(md: &str) -> Result<Self, std::convert::Infallible> {
        Ok(Self {
            markdown: md.to_owned(),
        })
    }

    pub fn from_plain_text(text: &str) -> Self {
        let mut md = String::with_capacity(text.len());
        for c in text.chars() {
            if "\\`*_{}[]<>()#+-.!|~".contains(c) {
                md.push('\\');
            }
            md.push(c);
        }
        Self { markdown: md }
    }
}

impl Color {
    pub fn red(&self) -> u8 {
        (self.0 >> 16) as u8
    }
    pub fn green(&self) -> u8 {
        (self.0 >> 8) as u8
    }
    pub fn blue(&self) -> u8 {
        self.0 as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_without_arguments_take_an_empty_list() {
        let c = Callbacks::default();
        c.register("ping", |v| {
            let (): () = serde_json::from_value(v).map_err(|e| e.to_string())?;
            Ok(serde_json::json!(true))
        });
        c.register("one", |v| {
            let (a,): (i32,) = serde_json::from_value(v).map_err(|e| e.to_string())?;
            Ok(serde_json::json!(a))
        });
        assert_eq!(
            c.call("ping", serde_json::json!([])),
            Ok(serde_json::json!(true))
        );
        assert_eq!(
            c.call("one", serde_json::json!([4])),
            Ok(serde_json::json!(4))
        );
    }
}
