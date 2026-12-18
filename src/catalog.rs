use gio::prelude::*;

pub const APP_ID: &str = "local.lilt.Launcher";
const OWN_ENTRY: &str = "local.lilt.Launcher.desktop";

/// A snapshot, safe to return from GIO's I/O pool. Keep no executable strings,
/// GObjects, image pixels or references to the desktop file cache.
#[derive(Debug)]
pub struct App {
    pub id: Box<str>,
    pub name: Box<str>,
    pub icon: Option<Box<str>>,
}

fn visible_id(id: &str, name: &str) -> bool {
    !id.is_empty() && id != OWN_ENTRY && !name.trim().is_empty()
}

/// GIO resolves XDG overrides, including Hidden tombstones, before this filter.
/// Calling all() also re-arms the AppInfoMonitor notification.
pub fn discover() -> Vec<App> {
    gio::AppInfo::all()
        .into_iter()
        // Avoid even retrieving localized names and IDs for hidden entries.
        .filter(|info| info.should_show())
        .filter_map(|info| {
            let id = info.id()?;
            let name = info.display_name();
            if !visible_id(&id, &name) {
                return None;
            }
            let icon = info
                .icon()
                .and_then(|icon| IconExt::to_string(&icon))
                .map(|description| description.as_str().into());
            Some(App {
                id: id.as_str().into(),
                name: name.as_str().into(),
                icon,
            })
        })
        .collect()
}

/// Resolve the selected ID again at dispatch. Never interpret Exec or pass
/// query text to a shell. An empty URI list requests a normal activation.
#[cfg(feature = "ui")]
pub fn launch(
    app: &App,
    context: &impl IsA<gio::AppLaunchContext>,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    let Some(info) = gio_unix::DesktopAppInfo::new(&app.id).filter(|info| {
        !info.is_hidden() && info.should_show() && info.display_name().as_str() == app.name.as_ref()
    }) else {
        done(Err(
            "The application changed or is no longer available.".into()
        ));
        return;
    };
    // Only Lilt's one-shot renderer override is private to the launcher.
    if std::env::var("LILT_INTERNAL_CAIRO").as_deref() == Ok("1") {
        context.unsetenv("LILT_INTERNAL_CAIRO");
        if std::env::var("GSK_RENDERER").as_deref() == Ok("cairo") {
            context.unsetenv("GSK_RENDERER");
        }
    }
    info.launch_uris_async(
        &[],
        Some(context),
        None::<&gio::Cancellable>,
        move |result| {
            done(result.map_err(|error| error.to_string()));
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_visible_identifiable_entries_other_than_ourselves() {
        let id = "editor.desktop";
        assert!(visible_id(id, "Editor"));
        assert!(!visible_id("", "Editor"));
        assert!(!visible_id(OWN_ENTRY, "Lilt"));
        assert!(!visible_id(id, "  "));
    }
}
