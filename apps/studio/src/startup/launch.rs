use std::{ffi::OsString, path::PathBuf};

#[derive(Debug, PartialEq)]
pub(crate) enum Launch {
    Normal,
    Preview,
    Project(PathBuf),
    SignIn,
    SignInTray,
}

impl Launch {
    pub fn parse(arg: Option<OsString>) -> Self {
        match arg {
            None => Self::Normal,
            Some(arg) if arg == "--preview" => Self::Preview,
            Some(arg) if cfg!(windows) && arg == "--windows-sign-in" => Self::SignIn,
            Some(arg) if cfg!(windows) && arg == "--windows-sign-in-tray" => Self::SignInTray,
            Some(path) => Self::Project(path.into()),
        }
    }

    pub fn at_sign_in(&self) -> bool {
        matches!(self, Self::SignIn | Self::SignInTray)
    }

    pub fn managed(&self) -> bool {
        *self == Self::Normal || self.at_sign_in()
    }

    pub fn project(&self) -> Option<PathBuf> {
        match self {
            Self::Project(path) => Some(pixel_show::manifest(path)),
            _ => None,
        }
    }
}

#[test]
fn normal_preview_and_explicit_projects_remain_distinct() {
    assert_eq!(Launch::parse(None), Launch::Normal);
    assert!(Launch::Normal.managed());
    assert_eq!(Launch::parse(Some("--preview".into())), Launch::Preview);
    assert!(!Launch::Preview.managed());
    let path = PathBuf::from("Project files/demo.json");
    let explicit = Launch::parse(Some(path.clone().into_os_string()));
    assert_eq!(explicit.project(), Some(path));
    assert!(!explicit.managed());
}
