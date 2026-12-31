//! `base`: where the app is on its server.

use schemars::JsonSchema;
use serde::Deserialize;
use sugar_path::SugarPath;
use url::Url;

/// The path of the app on its server, such as `/app/`, or the URL of its files, such as
/// `https://cdn.example/`. With `./` the build works in any folder. `/` by default.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(try_from = "String")]
#[schemars(with = "String")]
pub enum Base {
    /// It ends with a slash.
    Url(String),
    /// The URL of a file says where it is from the file that names it.
    Relative,
}

impl Default for Base {
    fn default() -> Self {
        Self::Url("/".into())
    }
}

impl TryFrom<String> for Base {
    type Error = String;

    fn try_from(mut text: String) -> Result<Self, String> {
        if ["", "./"].contains(&text.as_str()) {
            return Ok(Self::Relative);
        }
        if !text.starts_with('/') && !Url::parse(&text).is_ok_and(|url| url.has_host()) {
            return Err(format!(
                "\"{text}\" is not a path such as /app/, a URL such as https://cdn.example/, or ./"
            ));
        }
        if !text.ends_with('/') {
            text.push('/');
        }
        Ok(Self::Url(text))
    }
}

impl Base {
    /// The path of the app on the dev server and the preview.
    pub fn path(&self) -> String {
        match self {
            Self::Relative => "/".into(),
            Self::Url(url) => match Url::parse(url) {
                Ok(url) => url.path().to_string(),
                Err(_) => url.clone(),
            },
        }
    }

    /// The URL of a file of the build in `from`, another one.
    pub fn url(&self, file: &str, from: &str) -> String {
        let base = match self {
            Self::Url(base) => return format!("{base}{file}"),
            Self::Relative => from.rsplit_once('/').map_or("", |(folder, _)| folder),
        };
        let path = file.relative(base).display().to_string();
        if path.starts_with('.') { path } else { format!("./{path}") }
    }

    /// What `import.meta.env.BASE_URL` is.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Url(url) => url,
            Self::Relative => "./",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Base;

    #[test]
    fn urls() {
        let base = |text: &str| Base::try_from(text.to_string());
        let url = |text: &str, from: &str| base(text).unwrap().url("assets/a.png", from);
        assert_eq!(url("/", "index.html"), "/assets/a.png");
        assert_eq!(url("/app", "index.html"), "/app/assets/a.png");
        assert_eq!(url("https://cdn.example/x", "a.html"), "https://cdn.example/x/assets/a.png");
        assert_eq!(url("./", "index.html"), "./assets/a.png");
        assert_eq!(url("", "pages/deep/index.html"), "../../assets/a.png");
        assert_eq!(url("./", "assets/a.css"), "./a.png");
        assert_eq!(base("https://cdn.example/x/").unwrap().path(), "/x/");
        assert_eq!(base("./").unwrap().path(), "/");
        assert!(base("app").is_err());
    }
}
