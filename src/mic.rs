//! Microphone permission. macOS hands silent buffers to programs that were never given
//! microphone access, so ask for it as this program and show the state on screen.

// Only macOS asks for permission, so only there are all of these used.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MicStatus {
    NotAsked,
    Granted,
    Denied,
    Restricted,
    NotNeeded,
}

impl MicStatus {
    pub fn label(self) -> &'static str {
        match self {
            MicStatus::NotAsked => "Not asked yet",
            MicStatus::Granted => "Allowed",
            MicStatus::Denied => "Blocked in System Settings",
            MicStatus::Restricted => "Restricted by the system",
            MicStatus::NotNeeded => "No permission needed",
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::MicStatus;
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

    pub fn status() -> MicStatus {
        let Some(audio) = (unsafe { AVMediaTypeAudio }) else { return MicStatus::NotNeeded };
        let s = unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) };
        match s {
            AVAuthorizationStatus::Authorized => MicStatus::Granted,
            AVAuthorizationStatus::Denied => MicStatus::Denied,
            AVAuthorizationStatus::Restricted => MicStatus::Restricted,
            _ => MicStatus::NotAsked,
        }
    }

    /// Shows macOS's "allow microphone" question (only the first time).
    pub fn request() {
        let Some(audio) = (unsafe { AVMediaTypeAudio }) else { return };
        let block = block2::RcBlock::new(|_granted: objc2::runtime::Bool| {});
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &block) };
    }

    pub fn open_settings() {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
            .spawn();
    }

    extern "C" {
        fn responsibility_spawnattrs_setdisclaim(attrs: *mut libc::posix_spawnattr_t, disclaim: libc::c_int) -> libc::c_int;
    }

    /// Start this program again as its own "responsible" process, so macOS asks for the
    /// microphone on its behalf instead of silently using the launching app's permission.
    /// Returns the child's exit code when we relaunched, None when we should just run.
    pub fn relaunch_as_own_app() -> Option<i32> {
        use std::ffi::CString;
        if std::env::var_os("AIRWAVE_OWN_PROCESS").is_some() {
            // We are the relaunched copy: quit if the parent goes away.
            let parent = unsafe { libc::getppid() };
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if unsafe { libc::getppid() } != parent {
                    std::process::exit(0);
                }
            });
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        // Started from the installed app: macOS already asks for the microphone on its behalf.
        if exe.to_string_lossy().contains(".app/Contents/MacOS/") {
            return None;
        }
        let exe_c = CString::new(exe.to_string_lossy().as_bytes()).ok()?;
        let args: Vec<CString> = std::env::args().filter_map(|a| CString::new(a).ok()).collect();
        let mut argv: Vec<*mut libc::c_char> = args.iter().map(|a| a.as_ptr() as *mut _).collect();
        argv.push(std::ptr::null_mut());
        let mut envs: Vec<CString> = std::env::vars_os()
            .filter_map(|(k, v)| CString::new(format!("{}={}", k.to_string_lossy(), v.to_string_lossy())).ok())
            .collect();
        envs.push(CString::new("AIRWAVE_OWN_PROCESS=1").ok()?);
        let mut envp: Vec<*mut libc::c_char> = envs.iter().map(|e| e.as_ptr() as *mut _).collect();
        envp.push(std::ptr::null_mut());
        unsafe {
            let mut attr: libc::posix_spawnattr_t = std::mem::zeroed();
            if libc::posix_spawnattr_init(&mut attr) != 0 {
                return None;
            }
            responsibility_spawnattrs_setdisclaim(&mut attr, 1);
            let mut pid: libc::pid_t = 0;
            let rc = libc::posix_spawn(&mut pid, exe_c.as_ptr(), std::ptr::null(), &attr, argv.as_ptr(), envp.as_ptr());
            libc::posix_spawnattr_destroy(&mut attr);
            if rc != 0 {
                return None;
            }
            // Pass Ctrl+C / termination on to the child.
            static CHILD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
            CHILD.store(pid, std::sync::atomic::Ordering::SeqCst);
            extern "C" fn forward(sig: libc::c_int) {
                let pid = CHILD.load(std::sync::atomic::Ordering::SeqCst);
                if pid > 0 {
                    unsafe { libc::kill(pid, sig) };
                }
            }
            libc::signal(libc::SIGTERM, forward as *const () as libc::sighandler_t);
            libc::signal(libc::SIGINT, forward as *const () as libc::sighandler_t);
            libc::signal(libc::SIGHUP, forward as *const () as libc::sighandler_t);
            let mut status: libc::c_int = 0;
            loop {
                let r = libc::waitpid(pid, &mut status, 0);
                if r == pid {
                    break;
                }
                if r < 0 && *libc::__error() != libc::EINTR {
                    break;
                }
            }
            if libc::WIFEXITED(status) { Some(libc::WEXITSTATUS(status)) } else { Some(1) }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::MicStatus;
    pub fn status() -> MicStatus {
        MicStatus::NotNeeded
    }
    pub fn request() {}
    pub fn open_settings() {}
    pub fn relaunch_as_own_app() -> Option<i32> {
        None
    }
}

pub use imp::{open_settings, relaunch_as_own_app, request, status};
