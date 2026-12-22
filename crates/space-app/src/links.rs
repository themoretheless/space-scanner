//! One explicit, local folder action. URL delivery only pre-fills Go to folder.
use std::path::{Path, PathBuf};

pub fn folder_url(path: &Path) -> Option<String> {
    let absolute = std::path::absolute(path).ok()?;
    let mut url = url::Url::parse("space-scanner://open").ok()?;
    url.query_pairs_mut()
        .append_pair("path", absolute.to_str()?);
    Some(url.into())
}

pub use space_app::folder_link::parse_link;

pub fn parse_input(value: &str) -> Option<PathBuf> {
    if value.contains("://") {
        return parse_link(value);
    }
    if value == "~" || value.starts_with("~/") {
        let (home, _) = crate::downloads::user_folders()?;
        return Some(home.join(value.trim_start_matches('~').trim_start_matches('/')));
    }
    (!value.is_empty()).then(|| PathBuf::from(value))
}

#[cfg(target_os = "macos")]
pub mod mac {
    use objc2::rc::Retained;
    use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
    use objc2_foundation::{
        NSAppleEventDescriptor as Event, NSAppleEventManager as Manager, NSObject,
    };
    use std::cell::RefCell;
    use std::path::PathBuf;

    const URL: u32 = u32::from_be_bytes(*b"GURL");
    const DIRECT: u32 = u32::from_be_bytes(*b"----");
    thread_local! {
        static PENDING:RefCell<Option<PathBuf>>=const{RefCell::new(None)};
        static UI:RefCell<Option<egui::Context>>=const{RefCell::new(None)};
    }

    pub fn attach(ctx: egui::Context) {
        UI.with(|c| *c.borrow_mut() = Some(ctx));
    }
    pub fn take() -> Option<PathBuf> {
        PENDING.with(|p| p.take())
    }

    fn handle_url(event: &Event) {
        if let Some(path) = event
            .paramDescriptorForKeyword(DIRECT)
            .and_then(|desc| desc.stringValue())
            .and_then(|s| super::parse_link(&s.to_string()))
        {
            PENDING.with(|p| p.replace(Some(path)));
            UI.with(|c| {
                if let Some(ctx) = c.borrow().as_ref() {
                    ctx.request_repaint()
                }
            });
        }
    }

    #[test]
    fn native_url_event_delivers_the_local_path_once() {
        let event = Event::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
            URL, URL, None, -1, 0,
        );
        for url in [
            "space-scanner://delete?path=%2Ftmp",
            "space-scanner://open?path=%2Ftmp%2Fa%20b",
        ] {
            let direct = Event::descriptorWithString(&objc2_foundation::NSString::from_str(url));
            event.setParamDescriptor_forKeyword(&direct, DIRECT);
            handle_url(&event);
        }
        assert_eq!(take(), Some(PathBuf::from("/tmp/a b")));
        assert_eq!(take(), None);
    }

    define_class!(
        // SAFETY: NSObject subclass registered and retained on the AppKit main thread.
        #[unsafe(super=NSObject)]
        #[thread_kind=MainThreadOnly]
        #[name="SpaceScannerURLHandler"]
        struct Receiver;
        impl Receiver {
            #[unsafe(method(receiveURL:reply:))]
            fn receive(&self,event:&Event,_reply:Option<&Event>){
                handle_url(event);
            }
        }
    );
    pub struct Handler {
        _receiver: Retained<Receiver>,
    }
    impl Handler {
        pub fn install() -> Option<Self> {
            let mtm = MainThreadMarker::new()?;
            // SAFETY: NSObject init returns an owned receiver. Selector has the
            // two Apple event arguments and stays live until unregistration.
            unsafe {
                let receiver: Retained<Receiver> = msg_send![Receiver::alloc(mtm), init];
                Manager::sharedAppleEventManager()
                    .setEventHandler_andSelector_forEventClass_andEventID(
                        &receiver,
                        sel!(receiveURL:reply:),
                        URL,
                        URL,
                    );
                Some(Self {
                    _receiver: receiver,
                })
            }
        }
    }
    impl Drop for Handler {
        fn drop(&mut self) {
            Manager::sharedAppleEventManager().removeEventHandlerForEventClass_andEventID(URL, URL);
            UI.with(|c| c.take());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_link_round_trip_preserves_special_characters() {
        let path = std::env::temp_dir().join("test #+? & Ч");
        let link = folder_url(&path).unwrap();
        assert_eq!(parse_input(&link), Some(path.clone()));
        assert_eq!(
            parse_input(url::Url::from_file_path(&path).unwrap().as_str()),
            Some(path)
        );
        for bad in [
            "space-scanner://delete?path=/tmp",
            "file://host/some",
            "space-scanner://open?path=x",
            "space-scanner://open?path=/a&path=/b",
            "space-scanner://open?path=/a%00b",
            "https://example.org",
            "space-scanner://open?path=//server/folder",
        ] {
            assert!(parse_input(bad).is_none(), "{bad}");
        }
    }
}
