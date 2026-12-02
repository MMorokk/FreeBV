//! OS glue for FreeBV that needs `unsafe` FFI, kept out of the app crate
//! (which forbids unsafe code).
//!
//! - macOS: files double-clicked in Finder (or dropped on the Dock icon)
//!   reach a running app as an `application:openURLs:` message to the app
//!   delegate, not on the command line. winit's delegate doesn't answer it,
//!   so [`install_open_handler`] adds it and [`take_opened`] returns the
//!   files. Launch Services calls back "Set as default".
//! - Windows: [`notify_associations_changed`] tells Explorer to reload file
//!   associations after the registry changed. Release builds are GUI
//!   programs with no console window of their own, so command-line use
//!   calls [`attach_parent_console`] to print into the terminal it was
//!   started from.
//!
//! On other systems every function is a no-op.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
type Waker = Box<dyn Fn() + Send + Sync>;
static WAKER: OnceLock<Waker> = OnceLock::new();

/// Queues files the OS asked the app to open, and wakes the app.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn push_opened(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    if let Ok(mut q) = OPENED.lock() {
        q.extend(paths);
    }
    if let Some(w) = WAKER.get() {
        w();
    }
}

/// Starts listening for files the OS asks the app to open. Call once,
/// before the event loop starts: on macOS a double-clicked file arrives
/// while the app is still launching.
pub fn install_open_handler() {
    #[cfg(target_os = "macos")]
    macos::install_open_handler();
}

/// Called (from the main thread) when files arrive, so the UI can repaint.
pub fn set_waker(f: impl Fn() + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(f));
}

/// Files the OS asked the running app to open since the last call.
pub fn take_opened() -> Vec<PathBuf> {
    OPENED
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// Windows: tells Explorer that file associations changed, so icons and
/// "Open with" lists update now rather than after a sign-out.
pub fn notify_associations_changed() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
        // SAFETY: SHCNE_ASSOCCHANGED takes no item pointers; both are null
        // as the documentation requires.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
    }
}

/// Windows: lets a GUI-subsystem program print to the console of the
/// terminal that started it (cmd, PowerShell). Does nothing when output is
/// already redirected (a pipe or a file), when there is no parent console
/// (started from Explorer), or on other systems.
pub fn attach_parent_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Console::{
            AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
        };
        // SAFETY: GetStdHandle only reads the process's standard handle
        // table; AttachConsole takes a plain process id constant. Neither
        // takes pointers.
        unsafe {
            let out = GetStdHandle(STD_OUTPUT_HANDLE);
            if out.is_null() || out == INVALID_HANDLE_VALUE {
                AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::{bundle_id, default_handler, set_default_handler, uti_for_extension};

#[cfg(target_os = "macos")]
mod macos {
    use super::push_opened;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Sel};
    use objc2::{msg_send, sel};
    use objc2_foundation::{NSArray, NSString, NSURL};
    use std::ffi::c_void;
    use std::path::PathBuf;

    type CFStringRef = *const c_void;

    #[link(name = "CoreServices", kind = "framework")]
    extern "C" {
        static kUTTagClassFilenameExtension: CFStringRef;
        fn UTTypeCreatePreferredIdentifierForTag(
            class: CFStringRef,
            tag: CFStringRef,
            conforming_to: CFStringRef,
        ) -> CFStringRef;
        fn LSSetDefaultRoleHandlerForContentType(
            content_type: CFStringRef,
            role: u32,
            handler: CFStringRef,
        ) -> i32;
        fn LSCopyDefaultRoleHandlerForContentType(
            content_type: CFStringRef,
            role: u32,
        ) -> CFStringRef;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    /// kLSRolesAll.
    const ROLES_ALL: u32 = 0xFFFF_FFFF;

    fn cf(s: &Retained<NSString>) -> CFStringRef {
        // NSString and CFString are toll-free bridged.
        Retained::as_ptr(s) as CFStringRef
    }

    /// Takes ownership of a +1 CFString and returns its text.
    ///
    /// # Safety
    /// `s` is null or a CFString the caller owns (from a Create/Copy call).
    unsafe fn take_cf_string(s: CFStringRef) -> Option<String> {
        if s.is_null() {
            return None;
        }
        // SAFETY: a valid CFString is a valid NSString (toll-free bridged),
        // alive until the CFRelease below.
        let text = unsafe { &*(s as *const NSString) }.to_string();
        // SAFETY: the caller owns this reference.
        unsafe { CFRelease(s) };
        Some(text)
    }

    /// The type identifier macOS uses for files ending in `.ext`. Another
    /// app may have declared it; FreeBV's Info.plist declares the rest.
    pub fn uti_for_extension(ext: &str) -> Option<String> {
        let tag = NSString::from_str(ext);
        // SAFETY: valid CFStrings in; the result follows the Create rule
        // (+1), which take_cf_string releases.
        unsafe {
            take_cf_string(UTTypeCreatePreferredIdentifierForTag(
                kUTTagClassFilenameExtension,
                cf(&tag),
                std::ptr::null(),
            ))
        }
    }

    /// This app's bundle identifier; None when not run from a .app bundle.
    pub fn bundle_id() -> Option<String> {
        let cls = AnyClass::get(c"NSBundle")?;
        // SAFETY: +[NSBundle mainBundle] and -bundleIdentifier take no
        // arguments and return an object (or nil) that is autoreleased.
        unsafe {
            let bundle: *mut AnyObject = msg_send![cls, mainBundle];
            if bundle.is_null() {
                return None;
            }
            let id: *mut NSString = msg_send![bundle, bundleIdentifier];
            id.as_ref().map(|s| s.to_string())
        }
    }

    /// Makes `bundle` the default app for content type `uti`. The error is
    /// the Launch Services status code.
    pub fn set_default_handler(uti: &str, bundle: &str) -> Result<(), i32> {
        let (u, b) = (NSString::from_str(uti), NSString::from_str(bundle));
        // SAFETY: both arguments are valid CFStrings for the call's duration.
        let status = unsafe { LSSetDefaultRoleHandlerForContentType(cf(&u), ROLES_ALL, cf(&b)) };
        if status == 0 {
            Ok(())
        } else {
            Err(status)
        }
    }

    /// The bundle id of the default app for content type `uti`.
    pub fn default_handler(uti: &str) -> Option<String> {
        let u = NSString::from_str(uti);
        // SAFETY: valid CFString in; the result follows the Copy rule.
        unsafe { take_cf_string(LSCopyDefaultRoleHandlerForContentType(cf(&u), ROLES_ALL)) }
    }

    extern "C-unwind" fn open_urls(
        _this: &AnyObject,
        _cmd: Sel,
        _app: &AnyObject,
        urls: &NSArray<NSURL>,
    ) {
        let paths: Vec<PathBuf> = urls
            .iter()
            .filter_map(|url| url.path())
            .map(|p| PathBuf::from(p.to_string()))
            .collect();
        push_opened(paths);
    }

    /// Makes the app delegate answer `application:openURLs:`. The message
    /// comes before winit's applicationDidFinishLaunching when the app is
    /// started by double-clicking a file, before any hook could reach
    /// winit's delegate, so the method goes on NSObject, the delegate's
    /// superclass. Only NSApplication sends this message, and only to its
    /// own delegate, so other objects never see it.
    pub fn install_open_handler() {
        let Some(cls) = AnyClass::get(c"NSObject") else {
            return;
        };
        let name = sel!(application:openURLs:);
        if cls.instance_method(name).is_some() {
            return;
        }
        type Handler = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>);
        let handler: Handler = open_urls;
        // SAFETY: `handler` takes (self, _cmd, NSApplication*, NSArray*)
        // and returns void, which is what the "v@:@@" encoding says;
        // object references and raw object pointers have the same ABI.
        // class_addMethod only adds (never replaces) a method.
        unsafe {
            objc2::ffi::class_addMethod(
                cls as *const AnyClass as *mut AnyClass,
                name,
                std::mem::transmute::<Handler, objc2::runtime::Imp>(handler),
                c"v@:@@".as_ptr(),
            );
        }
    }
}
