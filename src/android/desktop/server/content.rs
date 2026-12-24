//! What was copied, in all the forms that apps ask for.

use std::{path::PathBuf, sync::Arc};

use base64::prelude::{Engine, BASE64_STANDARD};
use serde::{Deserialize, Serialize};

/// The names of plain text, the best first.
pub(super) const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];
/// The addresses of files, and of other things.
pub const URI_LIST: &str = "text/uri-list";
pub const HTML: &str = "text/html";
/// Whether files were cut, for the file managers of GTK, which paste nothing without it, and of KDE.
pub(super) const CUT: [&str; 2] = [
    "x-special/gnome-copied-files",
    "application/x-kde-cutselection",
];
/// Password managers mark their passwords with it.
pub(super) const SECRET: &str = "x-kde-passwordManagerHint";

/// Empty where there is nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Content {
    pub text: String,
    pub html: String,
    pub picture: Option<CopiedPicture>,
    pub files: Vec<PathBuf>,
    /// The files go away from where they are.
    pub cut: bool,
    /// Of a password manager.
    pub secret: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "(String, String)", into = "(String, String)")]
pub struct CopiedPicture {
    pub mime_type: String,
    pub data: Arc<[u8]>,
}

/// JSON has no bytes.
impl From<(String, String)> for CopiedPicture {
    fn from((mime_type, data): (String, String)) -> Self {
        let data = BASE64_STANDARD.decode(data).unwrap_or_default().into();
        Self { mime_type, data }
    }
}

impl From<CopiedPicture> for (String, String) {
    fn from(CopiedPicture { mime_type, data }: CopiedPicture) -> Self {
        (mime_type, BASE64_STANDARD.encode(data))
    }
}

impl From<String> for Content {
    fn from(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

impl From<&[PathBuf]> for Content {
    fn from(files: &[PathBuf]) -> Self {
        let paths: Vec<_> = files.iter().map(|it| it.to_string_lossy()).collect();
        Self {
            text: paths.join("\n"),
            files: files.into(),
            ..Self::default()
        }
    }
}

impl Content {
    pub fn is_empty(&self) -> bool {
        self.size() == 0 && self.files.is_empty()
    }

    /// How many bytes of memory it takes.
    pub fn size(&self) -> usize {
        let picture = self.picture.as_ref().map_or(0, |it| it.data.len());
        self.text.len() + self.html.len() + picture
    }

    pub(super) fn mime_types(&self) -> Vec<String> {
        let picture = self.picture.as_ref().map(|it| it.mime_type.as_str());
        let [html, text] = [&self.html, &self.text].map(|it| !it.is_empty());
        mime_types(!self.files.is_empty(), picture, html, text, self.secret)
    }

    pub(super) fn bytes(&self, mime_type: &str) -> Vec<u8> {
        let addresses = || {
            let addresses = self.files.iter().flat_map(reqwest::Url::from_file_path);
            addresses.map(String::from).collect::<Vec<_>>()
        };
        match (mime_type, &self.picture) {
            // That of a web page is just text.
            (URI_LIST, _) if self.files.is_empty() => self.text.clone().into(),
            (URI_LIST, _) => addresses().join("\r\n").into(),
            (it, _) if it == CUT[0] => {
                let action = if self.cut { "cut" } else { "copy" };
                format!("{action}\n{}", addresses().join("\n")).into()
            }
            (it, _) if it == CUT[1] => u8::from(self.cut).to_string().into(),
            (HTML, _) => self.html.clone().into(),
            (SECRET, _) => b"secret".into(),
            (it, Some(picture)) if it == picture.mime_type => picture.data.to_vec(),
            (it, _) if TEXT.contains(&it) => self.text.clone().into(),
            _ => Vec::new(),
        }
    }
}

/// How apps can have it.
pub fn mime_types(
    files: bool,
    picture: Option<&str>,
    html: bool,
    text: bool,
    secret: bool,
) -> Vec<String> {
    let files = [URI_LIST].into_iter().chain(CUT).filter(|_| files);
    let html = html.then_some(HTML);
    let text = TEXT.into_iter().filter(|_| text);
    let secret = secret.then_some(SECRET);
    let all = files.chain(picture).chain(html).chain(text).chain(secret);
    all.map(Into::into).collect()
}
