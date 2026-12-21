use windows::core::{IInspectable, Interface, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
};
use winit::event_loop::EventLoopProxy;

use crate::notification::NotificationSendError;
use crate::windowing::winit::app::CustomEvent;
use crate::windowing::winit::notifications::NotificationInfo;
use crate::WindowId;

/// The AppUserModelID Windows assigns to PowerShell: the fallback identity
/// for toasts when the process has no explicit AUMID of its own. Toasts
/// then (wrongly) report PowerShell as their origin — still better than
/// no notification at all.
const POWERSHELL_APP_ID: &str =
    "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe";

pub(super) async fn send_notification(
    notification_info: NotificationInfo,
    window_id: WindowId,
    proxy: EventLoopProxy<CustomEvent>,
) {
    let NotificationInfo {
        notification_content,
        on_error,
    } = notification_info;

    let app_id = unsafe { fetch_windows_app_id() }
        .ok()
        .unwrap_or_else(|| POWERSHELL_APP_ID.to_string());
    let proxy_clone = proxy.clone();
    // The toast XML carries the notification's data as its activation
    // (`launch`) arguments — the channel a click returns it through, the
    // same payload macOS round-trips via userInfo. (The toast-builder
    // crate this replaced had no way to set it: clicks could only focus.)
    let launch = escape_xml_attribute(notification_content.data().unwrap_or_default());
    let audio = if notification_content.play_sound() {
        ""
    } else {
        "<audio silent=\"true\"/>"
    };
    let xml = format!(
        "<toast launch=\"{launch}\" duration=\"short\">\
            <visual><binding template=\"ToastGeneric\">\
            <text hint-maxLines=\"1\">{}</text><text>{}</text>\
            </binding></visual>{audio}</toast>",
        escape_xml_text(notification_content.title()),
        escape_xml_text(notification_content.body()),
    );

    let show = |proxy_clone: EventLoopProxy<CustomEvent>| -> Result<(), windows::core::Error> {
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(&xml))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        // The Activated event surfaces its args as IInspectable; cast to
        // the toast args to read the launch arguments back.
        let handler: TypedEventHandler<ToastNotification, IInspectable> = TypedEventHandler::new(
            move |_: windows::core::Ref<ToastNotification>,
                  args: windows::core::Ref<IInspectable>| {
                let arguments = match &*args {
                    Some(insp) => insp
                        .cast::<ToastActivatedEventArgs>()
                        .and_then(|args| args.Arguments())
                        .map(|arguments| arguments.to_string())
                        .unwrap_or_default(),
                    None => String::new(),
                };
                let _ = proxy_clone.send_event(CustomEvent::NotificationClicked {
                    window_id,
                    data: (!arguments.is_empty()).then_some(arguments),
                });
                Ok(())
            },
        );
        toast.Activated(&handler)?;
        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(&app_id))?;
        notifier.Show(&toast)
    };

    if let Err(err) = show(proxy_clone) {
        let error = NotificationSendError::Other {
            error_message: err.to_string(),
        };

        let _ = proxy.send_event(CustomEvent::UpdateUIApp(Box::new(|ctx| {
            on_error(error, ctx);
        })));
    }
}

fn escape_xml_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_xml_attribute(text: &str) -> String {
    escape_xml_text(text)
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

unsafe fn fetch_windows_app_id() -> Result<String, anyhow::Error> {
    let app_id_pwstr = windows::Win32::UI::Shell::GetCurrentProcessExplicitAppUserModelID()
        .map_err(|win_err| {
            log::warn!("error retrieving Win32 AppUserModel ID: {win_err:?}");
            anyhow::anyhow!(win_err)
        })?;
    Ok(app_id_pwstr.to_string()?)
}
