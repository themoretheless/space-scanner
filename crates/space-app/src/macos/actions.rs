//! The native controls can only enqueue non-destructive commands.
use objc2::{define_class, msg_send, rc::Retained, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSButton, NSMenuItem};
use objc2_foundation::NSObject;
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Show,
    Choose,
    Refresh,
}

pub(super) struct Fields {
    action: Cell<Option<Action>>,
    ctx: egui::Context,
}

define_class!(
    // SAFETY: instances and callbacks are confined to the AppKit thread.
    #[unsafe(super=NSObject)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Fields]
    #[name="SpaceScannerCommandTarget"]
    pub(super) struct Target;

    impl Target {
        #[unsafe(method(spaceMenu:))]
        fn choose(&self,item:&NSMenuItem) {self.dispatch(item.tag());}

        #[unsafe(method(spaceButton:))]
        fn press(&self,item:&NSButton){self.dispatch(item.tag());}
    }
);
impl Target {
    pub(super) fn new(ctx: &egui::Context, mtm: MainThreadMarker) -> Retained<Self> {
        let fields = Fields {
            ctx: ctx.clone(),
            action: Cell::new(None),
        };
        // SAFETY: NSObject init takes ownership of this initialized subclass.
        unsafe { msg_send![super(Self::alloc(mtm).set_ivars(fields)), init] }
    }
    fn dispatch(&self, tag: isize) {
        let action = match tag {
            0 => Action::Show,
            1 => Action::Choose,
            2 => Action::Refresh,
            _ => return,
        };
        self.ivars().action.set(Some(action));
        self.ivars().ctx.request_repaint();
    }
    pub(super) fn take(&self) -> Option<Action> {
        self.ivars().action.take()
    }
}
