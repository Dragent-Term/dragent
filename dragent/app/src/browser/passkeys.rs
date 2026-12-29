//! Passkeys in the browser pane.
//!
//! macOS lets an app use passkeys only for its own website, unless Apple has
//! granted it the web browser entitlement, which release builds carry once
//! their provisioning profile has it (`scripts/package-macos.sh`). Without it
//! every request fails silently, so pages are told there are none (sites then
//! offer another way in), and one that asks anyway gets a bar that says why.

/// The web engine can use passkeys for any site. Windows' and Linux' engines
/// need no permission.
#[cfg(target_os = "macos")]
pub(super) fn available() -> bool {
    use std::ffi::c_void;

    use objc2_foundation::NSString;

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        fn SecTaskCreateFromSelf(allocator: *const c_void) -> *mut c_void;
        fn SecTaskCopyValueForEntitlement(
            task: *mut c_void,
            entitlement: *const c_void,
            error: *mut *mut c_void,
        ) -> *mut c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(object: *mut c_void);
    }

    static GRANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *GRANTED.get_or_init(|| {
        let name = NSString::from_str("com.apple.developer.web-browser.public-key-credential");
        // SAFETY: `NSString` is toll-free bridged to `CFString`; both objects
        // made here are released once.
        unsafe {
            let task = SecTaskCreateFromSelf(std::ptr::null());
            if task.is_null() {
                return false;
            }
            let value = SecTaskCopyValueForEntitlement(
                task,
                (&*name as *const NSString).cast(),
                std::ptr::null_mut(),
            );
            CFRelease(task);
            if value.is_null() {
                return false;
            }
            // Only ever granted as `true`; a refused one is absent.
            CFRelease(value);
            true
        }
    })
}

#[cfg(not(target_os = "macos"))]
pub(super) fn available() -> bool {
    true
}

/// Runs in every page while passkeys aren't available.
pub(super) const UNAVAILABLE_SCRIPT: &str = r#"(() => {
  const no = async () => false;
  const type = window.PublicKeyCredential;
  if (type) {
    type.isUserVerifyingPlatformAuthenticatorAvailable = no;
    type.isConditionalMediationAvailable = no;
  }
  const store = navigator.credentials;
  if (!store) return;
  for (const name of ['get', 'create']) {
    const original = store[name];
    if (typeof original !== 'function') continue;
    store[name] = function (options) {
      // A "conditional" request only fills a field's suggestions: not a prompt.
      if (options?.publicKey && options.mediation !== 'conditional') {
        try { window.ipc.postMessage('passkey'); } catch (_) {}
        return Promise.reject(new DOMException('Passkeys are not available here.', 'NotAllowedError'));
      }
      return original.call(this, options);
    };
  }
})();"#;

/// What the bar over the page says.
pub(super) fn prompt(host: &str) -> String {
    crate::i18n::translate_fmt(
        "browser.passkeys.host-asked-for-a-passkey-which-dragent-s-browser",
        "{host} asked for a passkey, which Dragent's browser can't use yet. Try another way to sign in.",
        &[("host", host)],
    )
}
