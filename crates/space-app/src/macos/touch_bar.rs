//! Optional AppKit Touch Bar with a folder picker and a drive refresh button.
use super::actions::{Action, Target};
use objc2::{rc::Retained, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSButton, NSCustomTouchBarItem, NSTouchBar, NSTouchBarItem};
use objc2_foundation::{NSArray, NSSet, NSString};

pub struct Controls {
    target: Retained<Target>,
    previous: Option<Retained<NSTouchBar>>,
    bar: Retained<NSTouchBar>,
    buttons: Vec<Retained<NSButton>>,
}
impl Controls {
    pub fn install(ctx: &egui::Context, labels: [&str; 2]) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let app = NSApplication::sharedApplication(mtm);
        let target = Target::new(ctx, mtm);
        let bar = NSTouchBar::new(mtm);
        let mut items: Vec<Retained<NSTouchBarItem>> = Vec::new();
        let mut buttons = Vec::new();
        for (i, id) in ["folder", "refresh"].into_iter().enumerate() {
            let name = NSString::from_str(&format!("com.themoretheless.space-scanner.{id}"));
            let item =
                NSCustomTouchBarItem::initWithIdentifier(NSCustomTouchBarItem::alloc(mtm), &name);
            // SAFETY: target implements spaceButton: and is retained until detachment.
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(labels[i]),
                    Some(&target),
                    Some(sel!(spaceButton:)),
                    mtm,
                )
            };
            button.setTag(i as isize + 1);
            item.setView(&button);
            items.push(item.into_super());
            buttons.push(button);
        }
        bar.setTemplateItems(&NSSet::from_retained_slice(&items));
        bar.setDefaultItemIdentifiers(&NSArray::from_retained_slice(
            &items.iter().map(|i| i.identifier()).collect::<Vec<_>>(),
        ));
        let previous = app.touchBar();
        app.setTouchBar(Some(&bar));
        Some(Self {
            target,
            bar,
            previous,
            buttons,
        })
    }
    pub fn take(&self) -> Option<Action> {
        self.target.take()
    }
}
impl Drop for Controls {
    fn drop(&mut self) {
        let app = NSApplication::sharedApplication(self.target.mtm());
        for button in &self.buttons {
            // SAFETY: release the callback before its target.
            unsafe {
                button.setTarget(None);
            }
        }
        if app
            .touchBar()
            .is_some_and(|bar| std::ptr::eq(&*bar, &*self.bar))
        {
            app.setTouchBar(self.previous.as_deref());
        }
    }
}
