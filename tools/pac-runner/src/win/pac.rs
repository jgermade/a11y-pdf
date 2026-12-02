//! Drives PAC's user interface.
//!
//! PAC has no command-line interface. Its main window is WinForms with DevExpress controls.
//! Every button is a Win32 child window whose window text is its (localized) label, so the
//! runner finds controls by enumerating windows and clicks them by posting mouse messages to
//! their handles: no real mouse input, and the machine stays usable. The file dialog is a
//! standard Win32 dialog driven with window messages. Results are read from the "Results in
//! detail" window through MSAA (see [`super::msaa`]).
//!
//! UI Automation is not used: the native UIA tree (`IUIAutomation`) does not contain PAC's
//! DevExpress buttons, while plain window enumeration sees all of them.

use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, EnumChildWindows, EnumWindows, GW_OWNER, GetClassNameW, GetClientRect, GetDlgCtrlID,
    GetDlgItem, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    SendMessageW, WM_CLOSE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_SETTEXT,
};
use windows::core::{BOOL, HSTRING, PWSTR, w};

use super::msaa::ResultTree;
use crate::result::RawRow;

/// Error type of this module.
pub type Result<T> = std::result::Result<T, String>;

/// Labels of the "Open document" button in PAC's UI languages.
const OPEN_DOCUMENT: &[&str] = &[
    "Open document",
    "Abrir documento",
    "Dokument öffnen",
    "Ouvrir le document",
];
/// Labels of the "Results in detail" button in PAC's UI languages.
const RESULTS_IN_DETAIL: &[&str] = &[
    "Results in detail",
    "Resultados en detalle",
    "Ergebnisse im Detail",
    "Résultats en détail",
];
/// Text that identifies PAC's main window title in every language.
const MAIN_WINDOW_TITLE: &str = "PDF Accessibility Checker";
/// Window class of standard dialogs (file dialog, message boxes).
const DIALOG_CLASS: &str = "#32770";
/// Control ID of the file name box in the standard file dialog.
const FILE_NAME_EDIT_ID: i32 = 1148;

// ---- Win32 helpers -------------------------------------------------------------------

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `&mut Vec<HWND>` passed by `top_level_windows` or
    // `child_windows`, valid for the duration of the enumeration.
    unsafe { (*(lparam.0 as *mut Vec<HWND>)).push(hwnd) };
    BOOL(1)
}

fn top_level_windows() -> Vec<HWND> {
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: `collect` only pushes into `found`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut found as *mut Vec<HWND> as isize)) };
    found
}

/// All descendant windows of `parent`.
fn child_windows(parent: HWND) -> Vec<HWND> {
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: `collect` only pushes into `found`, which outlives the call.
    let _ = unsafe {
        EnumChildWindows(
            Some(parent),
            Some(collect),
            LPARAM(&mut found as *mut Vec<HWND> as isize),
        )
    };
    found
}

fn text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: the buffer is valid for its length.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)])
}

fn class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer is valid for its length.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)])
}

fn enabled(hwnd: HWND) -> bool {
    // SAFETY: querying window state has no memory-safety requirements.
    unsafe { IsWindowEnabled(hwnd).as_bool() }
}

fn visible(hwnd: HWND) -> bool {
    // SAFETY: querying window state has no memory-safety requirements.
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

fn owner(hwnd: HWND) -> Option<HWND> {
    // SAFETY: querying window relations has no memory-safety requirements.
    unsafe { GetWindow(hwnd, GW_OWNER).ok() }
}

fn control_id(hwnd: HWND) -> i32 {
    // SAFETY: querying window state has no memory-safety requirements.
    unsafe { GetDlgCtrlID(hwnd) }
}

/// Clicks a control by posting mouse messages to its window (no real mouse input).
fn click(hwnd: HWND) -> Result<()> {
    let mut rect = RECT::default();
    // SAFETY: valid out pointer; posting messages has no memory-safety requirements.
    unsafe {
        GetClientRect(hwnd, &mut rect).map_err(|e| e.to_string())?;
        let lparam =
            LPARAM((((rect.bottom / 2) as isize) << 16) | ((rect.right / 2) as isize & 0xFFFF));
        PostMessageW(Some(hwnd), WM_LBUTTONDOWN, WPARAM(1), lparam).map_err(|e| e.to_string())?;
        sleep(Duration::from_millis(50));
        PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), lparam).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn close_window(hwnd: HWND) {
    // SAFETY: posting messages has no memory-safety requirements.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// Calls `f` until it returns `Some` or `timeout` has passed (at least once).
fn wait<T>(timeout: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if Instant::now() >= deadline {
            return None;
        }
        sleep(Duration::from_millis(250));
    }
}

/// File version of an executable, as `major.minor.build.revision`.
pub fn file_version(exe: &Path) -> Result<String> {
    let name = HSTRING::from(exe.as_os_str());
    // SAFETY: the buffer is sized by GetFileVersionInfoSizeW; VerQueryValueW returns a
    // pointer into that buffer, which outlives its use here.
    unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        if size == 0 {
            return Err(format!("{} has no version information", exe.display()));
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast())
            .map_err(|e| e.to_string())?;
        let mut info = std::ptr::null_mut();
        let mut len = 0;
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut info, &mut len).as_bool()
            || info.is_null()
        {
            return Err("no fixed file information".into());
        }
        let info = &*(info as *const VS_FIXEDFILEINFO);
        Ok(format!(
            "{}.{}.{}.{}",
            info.dwFileVersionMS >> 16,
            info.dwFileVersionMS & 0xFFFF,
            info.dwFileVersionLS >> 16,
            info.dwFileVersionLS & 0xFFFF
        ))
    }
}

/// Path of the executable of the process that owns `hwnd`.
fn process_image(hwnd: HWND) -> Option<PathBuf> {
    let mut pid = 0u32;
    // SAFETY: valid out pointer; the process handle is closed before returning and the
    // buffer is valid for the length passed.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        ok.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

/// Whether two paths name the same file (case-insensitive, as on NTFS by default).
fn same_file(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a).to_string_lossy().to_lowercase() == canon(b).to_string_lossy().to_lowercase()
}

// ---- PAC -----------------------------------------------------------------------------

/// A running PAC instance.
pub struct Pac {
    main: HWND,
}

impl Pac {
    /// Attaches to a running instance of `exe`, or starts it and waits for its main window.
    ///
    /// Only windows of a process running exactly `exe` are used: several PAC versions may be
    /// installed (for example a portable PAC 2024 next to PAC 2026), and results must be
    /// attributed to the version that produced them.
    pub fn attach_or_launch(exe: &Path) -> Result<Self> {
        super::msaa::init_com()?;
        let exe = std::fs::canonicalize(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
        if let Some(pac) = Self::ready(&exe) {
            return Ok(pac);
        }
        // PAC writes ONNX runtime logs to the console; detach its output so it neither
        // clutters ours nor keeps our pipes open after we exit.
        Command::new(&exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
        wait(Duration::from_secs(120), || Self::ready(&exe))
            .ok_or_else(|| "PAC did not show its main window within 120 s".into())
    }

    /// The running instance of `exe` if its main window is ready. At startup PAC first
    /// shows a splash window with the same title, so the window must also contain the
    /// "Open document" button.
    fn ready(exe: &Path) -> Option<Self> {
        top_level_windows()
            .into_iter()
            .filter(|&h| {
                visible(h)
                    && class(h).starts_with("WindowsForms10")
                    && text(h).contains(MAIN_WINDOW_TITLE)
                    && process_image(h).is_some_and(|p| same_file(&p, exe))
            })
            .map(|main| Self { main })
            .find(|pac| pac.control(OPEN_DOCUMENT).is_some())
    }

    /// The first descendant of the main window whose text is one of `labels`.
    fn control(&self, labels: &[&str]) -> Option<HWND> {
        child_windows(self.main)
            .into_iter()
            .find(|&h| labels.contains(&text(h).as_str()))
    }

    /// Visible top-level windows owned by the main window (dialogs, the details window).
    fn owned_windows(&self) -> Vec<HWND> {
        top_level_windows()
            .into_iter()
            .filter(|&h| visible(h) && owner(h) == Some(self.main))
            .collect()
    }

    fn file_dialog(&self) -> Option<(HWND, HWND)> {
        self.owned_windows()
            .into_iter()
            .filter(|&h| class(h) == DIALOG_CLASS)
            .find_map(|dialog| {
                child_windows(dialog)
                    .into_iter()
                    .find(|&c| class(c) == "Edit" && control_id(c) == FILE_NAME_EDIT_ID)
                    .map(|edit| (dialog, edit))
            })
    }

    /// Whether `hwnd` is a "Results in detail" window (its title starts with the label).
    fn is_details_window(hwnd: HWND) -> bool {
        let title = text(hwnd).to_lowercase();
        RESULTS_IN_DETAIL
            .iter()
            .any(|label| title.starts_with(&label.to_lowercase()))
    }

    fn details_windows(&self) -> Vec<HWND> {
        self.owned_windows()
            .into_iter()
            .filter(|&h| Self::is_details_window(h))
            .collect()
    }

    /// Closes a message PAC shows over its main window and returns its text.
    ///
    /// Messages are titled windows owned by the main window that are neither the file
    /// dialog nor a details window: Win32 message boxes, and PAC's own error report
    /// ("One or more checks could not be completed.", a WinForms window with a stack
    /// trace). Only the title and the short texts are kept, not the stack trace.
    fn dismiss_message(&self) -> Option<String> {
        let file_dialog = self.file_dialog().map(|(d, _)| d);
        let window = self.owned_windows().into_iter().find(|&h| {
            !text(h).is_empty() && Some(h) != file_dialog && !Self::is_details_window(h)
        })?;
        let texts: Vec<String> = child_windows(window)
            .into_iter()
            .map(text)
            .filter(|t| t.contains(' ') && t.chars().count() < 200)
            .collect();
        let message = format!("{}: {}", text(window), texts.join(" | "));
        // WM_CLOSE closes both kinds without depending on the button labels' language.
        close_window(window);
        let _ = wait(Duration::from_secs(5), || {
            (!visible(window) || !self.owned_windows().contains(&window)).then_some(())
        });
        Some(message)
    }

    fn close_details_windows(&self) {
        for hwnd in self.details_windows() {
            close_window(hwnd);
        }
        let _ = wait(Duration::from_secs(5), || {
            self.details_windows().is_empty().then_some(())
        });
    }

    fn open_file(&self, pdf: &Path) -> Result<()> {
        let open = wait(Duration::from_secs(30), || {
            self.control(OPEN_DOCUMENT).filter(|&h| enabled(h))
        })
        .ok_or("the Open document button is not available")?;
        click(open)?;
        let (dialog, edit) = wait(Duration::from_secs(15), || self.file_dialog())
            .ok_or("the file dialog did not open")?;
        let wide: Vec<u16> = pdf.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the synchronous
        // SendMessageW calls.
        unsafe {
            SendMessageW(edit, WM_SETTEXT, None, Some(LPARAM(wide.as_ptr() as isize)));
            let ok = GetDlgItem(Some(dialog), 1)
                .map_err(|e| format!("Open button of the file dialog: {e}"))?;
            SendMessageW(ok, BM_CLICK, None, None);
        }
        wait(Duration::from_secs(10), || {
            self.file_dialog().is_none().then_some(())
        })
        .ok_or("the file dialog did not close")?;
        Ok(())
    }

    /// Checks `pdf` and returns the rows of the result tree, and the messages PAC showed
    /// while checking (for example that some checks could not be completed, in which case
    /// the results are partial).
    ///
    /// `timeout` bounds the time PAC takes to check the file.
    pub fn check(
        &self,
        pdf: &Path,
        timeout: Duration,
        expand_only: Option<&HashSet<Vec<String>>>,
    ) -> Result<(Vec<RawRow>, Vec<String>)> {
        let file_name = pdf
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("file name is not UTF-8")?
            .to_owned();
        // A details window left open (possibly for a file with the same name) would be
        // taken for the new results.
        self.close_details_windows();
        self.open_file(pdf)?;

        // While PAC checks, its main window does not respond to clicks. Keep asking for the
        // details window until one for this file appears. After a message, PAC may still
        // show (partial) results; if it does not within three minutes, report the message.
        // (One minute was too short once on the veraPDF corpus.)
        let mut deadline = Instant::now() + timeout;
        let mut messages = Vec::new();
        let details = loop {
            if Instant::now() > deadline {
                return Err(if messages.is_empty() {
                    format!("PAC did not finish within {} s", timeout.as_secs())
                } else {
                    format!("PAC message without results: {}", messages.join(" / "))
                });
            }
            if let Some(message) = self.dismiss_message() {
                messages.push(message);
                deadline = deadline.min(Instant::now() + Duration::from_secs(180));
                continue;
            }
            if let Some(button) = self
                .control(RESULTS_IN_DETAIL)
                .filter(|&h| enabled(h) && enabled(self.main))
            {
                click(button)?;
                let found = wait(Duration::from_secs(3), || {
                    self.details_windows()
                        .into_iter()
                        .find(|&h| text(h).ends_with(file_name.as_str()))
                });
                if let Some(window) = found {
                    break window;
                }
                // A details window for the previous file: close it and wait.
                self.close_details_windows();
            }
            sleep(Duration::from_millis(500));
        };
        let rows = Self::read_tree(details, expand_only);
        close_window(details);
        Ok((rows?, messages))
    }

    fn read_tree(details: HWND, expand_only: Option<&HashSet<Vec<String>>>) -> Result<Vec<RawRow>> {
        let tree = wait(Duration::from_secs(10), || {
            child_windows(details)
                .into_iter()
                .find_map(|h| ResultTree::open(h).ok())
        })
        .ok_or("no result tree in the details window")?;
        tree.walk(expand_only)
    }
}
