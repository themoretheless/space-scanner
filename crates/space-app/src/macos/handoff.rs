//! Local Handoff scaffold. No activity is advertised in development builds.
//! The only payload is the known screen identifier. Never serialize a scan.
use crate::Mode;
use objc2::{rc::Retained, AnyThread};
use objc2_foundation::{NSString, NSUserActivity};

const HOME: &str = "com.themoretheless.space-scanner.home";
const CLEAN: &str = "com.themoretheless.space-scanner.quick-clean";
const FOLDERS: &str = "com.themoretheless.space-scanner.folders";

pub fn prepare(screen: Mode) -> Retained<NSUserActivity> {
    let kind = match screen {
        Mode::Home => HOME,
        Mode::Clean => CLEAN,
        Mode::Explore => FOLDERS,
    };
    let activity =
        NSUserActivity::initWithActivityType(NSUserActivity::alloc(), &NSString::from_str(kind));
    activity.setEligibleForHandoff(false);
    activity.setEligibleForSearch(false);
    activity.setEligibleForPublicIndexing(false);
    activity.setEligibleForPrediction(false);
    activity.setSupportsContinuationStreams(false);
    activity
}

pub fn screen(activity: &NSUserActivity) -> Option<Mode> {
    if activity.userInfo().is_some_and(|d| d.count() != 0)
        || activity.webpageURL().is_some()
        || activity.referrerURL().is_some()
        || activity.supportsContinuationStreams()
    {
        return None;
    }
    match activity.activityType().to_string().as_str() {
        HOME => Some(Mode::Home),
        CLEAN => Some(Mode::Clean),
        FOLDERS => Some(Mode::Explore),
        _ => None,
    }
}

#[test]
fn handoff_accepts_only_screens_without_user_data() {
    use objc2_foundation::NSURL;
    for mode in [Mode::Home, Mode::Clean, Mode::Explore] {
        let activity = prepare(mode);
        assert_eq!(screen(&activity), Some(mode));
        assert!(activity.title().is_none() && activity.userInfo().is_none_or(|d| d.count() == 0));
        assert!(
            !activity.isEligibleForHandoff()
                && !activity.isEligibleForSearch()
                && !activity.isEligibleForPublicIndexing()
                && !activity.isEligibleForPrediction()
        );
        activity.setWebpageURL(
            NSURL::URLWithString(&NSString::from_str("https://example.invalid/")).as_deref(),
        );
        assert_eq!(screen(&activity), None);
        activity.invalidate();
    }
    let unknown = NSUserActivity::initWithActivityType(
        NSUserActivity::alloc(),
        &NSString::from_str("com.themoretheless.space-scanner.delete"),
    );
    assert_eq!(screen(&unknown), None);
    unknown.invalidate();
}
