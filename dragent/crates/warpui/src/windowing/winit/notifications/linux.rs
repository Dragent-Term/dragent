use futures::FutureExt;
use winit::event_loop::EventLoopProxy;

use crate::notification::NotificationSendError;
use crate::windowing::winit::app::CustomEvent;
use crate::windowing::winit::notifications::NotificationInfo;
use crate::WindowId;

pub(super) async fn send_notification(
    notification_info: NotificationInfo,
    window_id: WindowId,
    proxy: EventLoopProxy<CustomEvent>,
) {
    let NotificationInfo {
        notification_content,
        on_error,
    } = notification_info;

    let mut notification = notify_rust::Notification::new();
    notification
        .summary(notification_content.title())
        .body(notification_content.body());
    // The default action is what the server fires when the notification
    // body itself is clicked; waiting on it (below) is also what keeps
    // the notification alive on servers that drop unhandled ones.
    notification.action("default", "Open");

    let data = notification_content.data().map(str::to_string);
    let proxy_clone = proxy.clone();
    notification
        .show_async()
        .then(|handle| async move {
            match handle {
                Ok(handle) => {
                    // wait_for_action blocks until the notification is
                    // acted on or closed, so it runs on its own thread in
                    // the `blocking` crate threadpool — which also keeps
                    // the handle (and the shown notification) alive, as
                    // the previous on_close handler did.
                    blocking::unblock(move || {
                        handle.wait_for_action(|action| {
                            if action == "default" {
                                let _ = proxy_clone.send_event(CustomEvent::NotificationClicked {
                                    window_id,
                                    data,
                                });
                            }
                        });
                    })
                    .await;
                }
                Err(err) => {
                    // Always consider the error to be a `NotificationSendError::Other`.
                    // Dbus does not report if a notification couldn't be shown because
                    // the application didn't have permissions, so we can never return a
                    // `NotificationSendError::PermissionDenied` error.
                    let error = NotificationSendError::Other {
                        error_message: err.to_string(),
                    };

                    let _ = proxy.send_event(CustomEvent::UpdateUIApp(Box::new(|ctx| {
                        on_error(error, ctx);
                    })));
                }
            }
        })
        .await
}
