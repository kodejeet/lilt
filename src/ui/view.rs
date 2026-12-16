use adw::{gtk, prelude::*};
use lilt::catalog::App;

pub struct View {
    pub entry: gtk::Entry,
    pub list: gtk::ListBox,
    pub rows: Vec<Row>,
    message: gtk::Label,
}

pub struct Row {
    pub widget: gtk::ListBoxRow,
    image: gtk::Image,
    label: gtk::Label,
}

impl View {
    pub fn new(window: &adw::ApplicationWindow, count: usize) -> Self {
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        inset(&header, 16, 10);
        let entry = gtk::Entry::builder()
            .placeholder_text("Search applications")
            .has_frame(false)
            .hexpand(true)
            .max_length(lilt::search::MAX_QUERY as i32)
            .build();
        entry.set_primary_icon_name(Some("system-search-symbolic"));
        entry.add_css_class("title-2");
        let escape = gtk::Label::new(Some("Esc"));
        escape.add_css_class("dim-label");
        escape.add_css_class("caption");
        header.append(&entry);
        header.append(&escape);
        panel.append(&header);
        panel.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.set_activate_on_single_click(true);
        list.set_focusable(false);
        let rows = (0..count).map(|_| Row::new(&list)).collect();
        panel.append(&list);

        let message = gtk::Label::new(None);
        message.add_css_class("dim-label");
        message.set_wrap(true);
        message.set_max_width_chars(48);
        inset(&message, 18, 18);
        panel.append(&message);
        window.set_content(Some(&panel));
        Self {
            entry,
            list,
            rows,
            message,
        }
    }

    pub fn status(&self, message: &str) {
        if !message.is_empty() {
            self.message.set_text(message);
        }
        self.message.set_visible(!message.is_empty());
    }

    pub fn select(&self, position: usize) {
        self.list.select_row(Some(&self.rows[position].widget));
    }
}

fn inset(widget: &impl IsA<gtk::Widget>, horizontal: i32, vertical: i32) {
    widget.set_margin_start(horizontal);
    widget.set_margin_end(horizontal);
    widget.set_margin_top(vertical);
    widget.set_margin_bottom(vertical);
}

impl Row {
    fn new(list: &gtk::ListBox) -> Self {
        let widget = gtk::ListBoxRow::new();
        widget.set_focusable(false);
        widget.set_visible(false);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        inset(&content, 10, 5);
        let image = gtk::Image::new();
        image.set_pixel_size(28);
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.append(&image);
        content.append(&label);
        widget.set_child(Some(&content));
        list.append(&widget);
        Self {
            widget,
            image,
            label,
        }
    }

    pub fn set(&self, app: Option<&App>) {
        let Some(app) = app else {
            self.widget.set_visible(false);
            self.image.clear();
            self.label.set_text("");
            return;
        };
        self.label.set_text(&app.name);
        // Accept only theme names and local files. GTK resolves and caches
        // the actual pixels for the current scale factor and icon theme.
        let icon = app
            .icon
            .as_deref()
            .and_then(|description| gio::Icon::for_string(description).ok())
            .filter(|icon| {
                icon.is::<gio::ThemedIcon>()
                    || icon
                        .downcast_ref::<gio::FileIcon>()
                        .is_some_and(|file| file.file().is_native())
            });
        if let Some(icon) = icon {
            self.image.set_from_gicon(&icon);
        } else {
            self.image.set_icon_name(Some("application-x-executable"));
        }
        self.widget.set_visible(true);
    }
}
