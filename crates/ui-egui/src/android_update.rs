//! Android: a quiet check for a newer NoteCraft build at start, and a prompt when one exists.
//!
//! The Android build is published by its own workflow as the `notecraft-android-latest` prerelease
//! (see `.github/workflows/android-release.yml`). Its title carries the release name and the build
//! number ("NoteCraft for Android v0.1 (build 42)"), and the build number is what this app compares.
//! The check runs once per start, only when Options has not turned it off, and speaks up only when
//! a newer build exists: an up-to-date answer or a failed request stays silent.
//!
//! Nothing is installed here. Download opens the release page or the APK in the browser, and
//! Android asks before it installs the APK over this one. Desktop builds have no build number, so
//! they never run this check; they keep the shared `craft_update` prompt.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError};

/// Where every NoteCraft Android build is listed.
pub const RELEASES_PAGE: &str = "https://github.com/Azurehawke/notecraft/releases";

/// GitHub's answer for the latest Android build (the fixed tag the workflow publishes).
pub const LATEST_API: &str = "https://api.github.com/repos/Azurehawke/notecraft/releases/tags/notecraft-android-latest";

/// This build's number, set by the Android workflow; `None` for any other build.
pub fn current_build() -> Option<u64> {
    option_env!("NOTECRAFT_ANDROID_BUILD").and_then(|b| b.trim().parse().ok())
}

/// The newest Android build, as GitHub describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Latest {
    /// The release name, such as `v0.1`.
    pub version: String,
    /// The build number, which grows with every build.
    pub build: u64,
    /// Where to get it: the APK when GitHub lists one, else the releases page.
    pub url: String,
}

/// Reads GitHub's answer for the Android release. The answer is untrusted: only addresses under
/// [`RELEASES_PAGE`] are ever offered, and anything else falls back to the releases page.
pub fn parse_latest(body: &str) -> Result<Latest, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("unreadable answer ({e})"))?;
    let title = v["name"].as_str().unwrap_or_default();
    let (head, rest) = title.split_once(" (build ").ok_or("no NoteCraft build found")?;
    let build = rest.split_once(')').and_then(|(n, _)| n.trim().parse::<u64>().ok()).ok_or("no NoteCraft build found")?;
    let version = head.rsplit(' ').next().filter(|v| v.starts_with('v')).ok_or("no NoteCraft version found")?.to_string();
    let ours = |u: &str| {
        u.strip_prefix(RELEASES_PAGE).is_some_and(|rest| rest.starts_with('/') && !rest.contains(['?', '#', '\\', ' ']) && !rest.contains(".."))
    };
    let apk = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["browser_download_url"].as_str())
        .find(|u| ours(u) && u.ends_with(".apk"))
        .map(str::to_string);
    let url = apk.or_else(|| v["html_url"].as_str().filter(|u| ours(u)).map(str::to_string)).unwrap_or_else(|| RELEASES_PAGE.to_string());
    Ok(Latest { version, build, url })
}

/// Whether `latest` is a newer build than this one. A build with no number is never told one is
/// newer, so a desktop or local build stays silent.
pub fn is_newer(latest: u64, current: Option<u64>) -> bool {
    current.is_some_and(|current| latest > current)
}

#[derive(Default)]
struct State {
    started: bool,
    pending: Option<Receiver<Result<Latest, String>>>,
    offer: Option<Latest>,
}

static STATE: Mutex<State> = Mutex::new(State { started: false, pending: None, offer: None });

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    // A poisoned lock only means a panic happened elsewhere while it was held; the state is still
    // plain data, so keep using it rather than losing the prompt.
    let mut guard = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut guard)
}

/// Starts the check once per run, when `enabled` (Options does not turn the start check off and the
/// first-use wizard is finished). Does nothing in a build without a number.
pub fn start_check(enabled: bool) {
    if !enabled || current_build().is_none() {
        return;
    }
    let started = with_state(|s| std::mem::replace(&mut s.started, true));
    if started {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    with_state(|s| s.pending = Some(rx));
    std::thread::spawn(move || {
        // The receiver is gone only if the app has closed; nothing to report to then.
        let _ = tx.send(fetch_latest());
    });
}

#[cfg(target_os = "android")]
fn fetch_latest() -> Result<Latest, String> {
    let body = crate::java::https_get(LATEST_API).ok_or("could not reach GitHub")?;
    parse_latest(&body)
}

#[cfg(not(target_os = "android"))]
fn fetch_latest() -> Result<Latest, String> {
    Err("the Android update check runs only on Android".into())
}

/// Picks up a finished check, then shows the prompt when a newer build exists. Call once per frame.
pub fn poll(ctx: &egui::Context) {
    let answer = with_state(|s| {
        let rx = s.pending.as_ref()?;
        match rx.try_recv() {
            Ok(answer) => {
                s.pending = None;
                Some(answer)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                s.pending = None;
                None
            }
        }
    });
    if let Some(Ok(latest)) = answer {
        if is_newer(latest.build, current_build()) {
            with_state(|s| s.offer = Some(latest));
            ctx.request_repaint();
        }
    }
}

/// The prompt, while a newer build is on offer. Download opens its page in the browser; Later
/// closes the prompt until the next start.
pub fn dialog(ctx: &egui::Context) {
    let Some(latest) = with_state(|s| s.offer.clone()) else {
        return;
    };
    let current = current_build().map(format_build).unwrap_or_default();
    let mut close = false;
    let mut download = false;
    egui::Window::new(crate::tl!("NoteCraft update")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
        ctx,
        |ui| {
            ui.set_max_width(360.0);
            ui.label(format!("{} {} ({}) {}", crate::tl!("NoteCraft"), latest.version, format_build(latest.build), crate::tl!("is available.")));
            ui.label(format!("{} {current}.", crate::tl!("You have")));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(crate::tl!("Download")).clicked() {
                    download = true;
                    close = true;
                }
                if ui.button(crate::tl!("Later")).clicked() {
                    close = true;
                }
            });
        },
    );
    if download {
        ctx.open_url(egui::OpenUrl::new_tab(latest.url.clone()));
    }
    if close {
        with_state(|s| s.offer = None);
    }
}

fn format_build(build: u64) -> String {
    format!("build {build}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://github.com/Azurehawke/notecraft/releases";

    #[test]
    fn the_build_number_and_version_are_read_from_the_title() {
        let body = format!(r#"{{"name":"NoteCraft for Android v0.1 (build 42)","html_url":"{PAGE}/tag/notecraft-android-latest"}}"#);
        let latest = parse_latest(&body).expect("a build");
        assert_eq!(latest.build, 42);
        assert_eq!(latest.version, "v0.1");
    }

    #[test]
    fn the_apk_is_offered_when_listed_and_the_releases_page_otherwise() {
        let apk = format!("{PAGE}/download/notecraft-android-latest/notecraft-0.1-android-arm64.apk");
        let body =
            format!(r#"{{"name":"NoteCraft for Android v0.1 (build 42)","html_url":"{PAGE}/tag/x","assets":[{{"browser_download_url":"{apk}"}}]}}"#);
        assert_eq!(parse_latest(&body).expect("a build").url, apk);
        let no_assets = format!(r#"{{"name":"NoteCraft for Android v0.1 (build 42)","html_url":"{PAGE}/tag/x"}}"#);
        assert_eq!(parse_latest(&no_assets).expect("a build").url, format!("{PAGE}/tag/x"));
    }

    #[test]
    fn addresses_outside_our_releases_are_never_offered() {
        let body = r#"{"name":"NoteCraft for Android v0.1 (build 42)","html_url":"https://example.com/x","assets":[{"browser_download_url":"https://example.com/evil.apk"}]}"#;
        assert_eq!(parse_latest(body).expect("a build").url, RELEASES_PAGE);
        let traversal = format!(r#"{{"name":"NoteCraft for Android v0.1 (build 42)","html_url":"{PAGE}/../../x"}}"#);
        assert_eq!(parse_latest(&traversal).expect("a build").url, RELEASES_PAGE);
    }

    #[test]
    fn a_title_without_a_build_number_is_refused() {
        assert!(parse_latest(r#"{"name":"NoteCraft for Android v0.1"}"#).is_err());
        assert!(parse_latest(r#"{"name":"NoteCraft for Android v0.1 (build x)"}"#).is_err());
        assert!(parse_latest("not json").is_err());
    }

    #[test]
    fn only_a_higher_build_is_newer_and_a_build_without_a_number_never_is() {
        assert!(is_newer(43, Some(42)));
        assert!(!is_newer(42, Some(42)));
        assert!(!is_newer(41, Some(42)));
        assert!(!is_newer(43, None));
    }
}
