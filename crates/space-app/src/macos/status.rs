//! Optional native menu extra. AppKit owns no scan or deletion logic.
pub use super::actions::Action;
use super::actions::Target;
use objc2::{rc::Retained, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSImage, NSMenu, NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::NSString;

pub struct Status {
    pub item: Retained<NSStatusItem>,
    target: Retained<Target>,
}

impl Status {
    pub fn install(ctx: &egui::Context, labels: [&str; 3]) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let target = Target::new(ctx, mtm);
        let menu = NSMenu::new(mtm);
        for (n, label) in labels.iter().enumerate() {
            // SAFETY: the action is an NSMenuItem target method above. Status
            // retains its target until the menu is detached.
            let item = unsafe {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(label),
                    Some(sel!(spaceMenu:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(n as isize);
            unsafe {
                item.setTarget(Some(&target));
            }
        }
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let status = Self { item, target };
        let button = status.item.button(mtm)?;
        let app = NSString::from_str("Space Scanner");
        button.setToolTip(Some(&app));
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("internaldrive"),
            Some(&app),
        ) {
            image.setTemplate(true);
            button.setImage(Some(&image));
        } else {
            button.setTitle(&app);
        }
        status.item.setMenu(Some(&menu));
        Some(status)
    }
    pub fn take(&self) -> Option<Action> {
        self.target.take()
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        if let Some(menu) = self.item.menu(self.target.mtm()) {
            for index in 0..menu.numberOfItems() {
                if let Some(item) = menu.itemAtIndex(index) {
                    // SAFETY: clear the weak action target before releasing it.
                    unsafe {
                        item.setTarget(None);
                    }
                }
            }
        }
        self.item.setMenu(None);
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}
