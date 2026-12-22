//! A Finder service may propose a single local folder. Only the app's
//! Go to folder dialog can confirm it, with no disk access in the callback.
use objc2::{
    define_class, msg_send, rc::Retained, runtime::AnyObject, DefinedClass, MainThreadMarker,
    MainThreadOnly,
};
use objc2_app_kit::{NSApplication, NSPasteboard};
use objc2_foundation::{NSObject, NSString};
use std::{cell::RefCell, path::PathBuf};

struct Fields {
    ctx: egui::Context,
    pending: RefCell<Option<PathBuf>>,
    error: String,
}

fn selection(board: &NSPasteboard) -> Option<PathBuf> {
    let items = board.pasteboardItems()?;
    if items.len() != 1 {
        return None;
    }
    let raw = items
        .firstObject()?
        .stringForType(&NSString::from_str("public.file-url"))?
        .to_string();
    if !raw.starts_with("file:///") {
        return None;
    }
    let path = crate::folder_link::parse_link(&raw)?;
    let display = path.to_str()?;
    (display.trim() == display && !display.contains("://")).then_some(path)
}

define_class!(
    // SAFETY: the registered method matches the AppKit service signature.
    #[unsafe(super=NSObject)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Fields]
    #[name="SpaceScannerFolderService"]
    struct Receiver;

    impl Receiver {
        #[unsafe(method(openSpaceFolder:userData:error:))]
        unsafe fn receive(&self,board:&NSPasteboard,_user_data:Option<&NSString>,error:*mut *mut NSString){
            let fields=self.ivars();
            if let Some(path)=selection(board).filter(|_|fields.pending.borrow().is_none()){
                fields.pending.replace(Some(path));
                fields.ctx.request_repaint();
            }else if !error.is_null(){
                // SAFETY: AppKit supplies writable, autoreleased NSString output.
                unsafe{*error=Retained::autorelease_ptr(NSString::from_str(&fields.error));}
            }
        }
    }
);

pub struct Provider {
    receiver: Retained<Receiver>,
    prior: Option<Retained<AnyObject>>,
}
impl Provider {
    pub fn install(ctx: &egui::Context, error: &str) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let app = NSApplication::sharedApplication(mtm);
        let prior = app.servicesProvider();
        let receiver = Receiver::alloc(mtm).set_ivars(Fields {
            ctx: ctx.clone(),
            pending: RefCell::new(None),
            error: error.to_owned(),
        });
        // SAFETY: provider owns the receiver until deregistration.
        let receiver: Retained<Receiver> = unsafe { msg_send![super(receiver), init] };
        unsafe {
            app.setServicesProvider(Some(&receiver));
        }
        Some(Self { receiver, prior })
    }
    pub fn take(&self) -> Option<PathBuf> {
        self.receiver.ivars().pending.take()
    }
}
impl Drop for Provider {
    fn drop(&mut self) {
        let app = NSApplication::sharedApplication(self.receiver.mtm());
        if app.servicesProvider().is_some_and(|p| {
            std::ptr::eq(
                Retained::as_ptr(&p),
                Retained::as_ptr(&self.receiver).cast(),
            )
        }) {
            // SAFETY: restore only the provider returned by this application.
            unsafe {
                app.setServicesProvider(self.prior.as_deref());
            }
        }
    }
}
