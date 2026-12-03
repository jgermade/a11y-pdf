//! Reads PAC's result tree through MSAA (`IAccessible`).
//!
//! The tree is a DevExpress TreeList. UI Automation does not see its rows, but its MSAA
//! implementation does: the client object has a "Header Panel" and a "Data Panel" child,
//! and the Data Panel has one child per row whose value is `name;passed;warned;failed`.
//! The list is virtualized: rows outside the viewport are INVISIBLE and report neither
//! their expansion state nor a location, so the walk scrolls row by row.

use std::collections::HashSet;
use std::thread::sleep;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, IDispatch};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    AccessibleChildren, AccessibleObjectFromWindow, IAccessible,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, OBJID_CLIENT, PostMessageW, WM_MOUSEWHEEL,
};
use windows::core::Interface;

use crate::result::{RawRow, depths_from_x, parse_value};

const STATE_INVISIBLE: i32 = 0x8000;
const STATE_COLLAPSED: i32 = 0x400;

/// Error type of this module.
pub type Result<T> = std::result::Result<T, String>;

/// Initializes COM on the calling thread (needed before any MSAA call).
pub fn init_com() -> Result<()> {
    // SAFETY: called once per thread before any COM use; a single-threaded apartment is
    // what MSAA clients expect.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
        .map_err(|e| format!("CoInitializeEx: {e}"))
}

fn self_id() -> VARIANT {
    VARIANT::from(0i32)
}

fn com<T>(r: windows::core::Result<T>, what: &str) -> Result<T> {
    r.map_err(|e| format!("{what}: {e}"))
}

/// The MSAA client object of a window.
fn from_window(hwnd: HWND) -> Result<IAccessible> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` receives an interface pointer of type `IAccessible::IID`; ownership of
    // that reference is taken over by `from_raw` below.
    unsafe {
        com(
            AccessibleObjectFromWindow(hwnd, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut raw),
            "AccessibleObjectFromWindow",
        )?;
    }
    if raw.is_null() {
        return Err("window has no MSAA client object".into());
    }
    // SAFETY: `raw` is a non-null `IAccessible` pointer with one reference owned by us.
    Ok(unsafe { IAccessible::from_raw(raw) })
}

/// The children of an accessible object that are full objects (not simple child IDs).
fn children(parent: &IAccessible) -> Result<Vec<IAccessible>> {
    // SAFETY: plain COM calls on a live interface; `kids` is sized to the reported count and
    // `got` tells how many entries were filled.
    unsafe {
        let count = com(parent.accChildCount(), "accChildCount")?;
        let mut kids = vec![VARIANT::default(); usize::try_from(count).unwrap_or(0)];
        let mut got = 0;
        com(
            AccessibleChildren(parent, 0, &mut kids, &mut got),
            "AccessibleChildren",
        )?;
        kids.truncate(usize::try_from(got).unwrap_or(0));
        Ok(kids
            .iter()
            .filter_map(|v| IDispatch::try_from(v).ok())
            .filter_map(|d| d.cast::<IAccessible>().ok())
            .collect())
    }
}

fn name(acc: &IAccessible) -> String {
    // SAFETY: COM call on a live interface.
    unsafe {
        acc.get_accName(&self_id())
            .map(|s| s.to_string())
            .unwrap_or_default()
    }
}

fn value(acc: &IAccessible) -> Result<String> {
    // SAFETY: COM call on a live interface.
    unsafe { com(acc.get_accValue(&self_id()), "get_accValue").map(|s| s.to_string()) }
}

fn state(acc: &IAccessible) -> Result<i32> {
    // SAFETY: COM call on a live interface.
    let v = unsafe { com(acc.get_accState(&self_id()), "get_accState")? };
    i32::try_from(&v).map_err(|e| format!("accState is not an integer: {e}"))
}

fn location_x(acc: &IAccessible) -> Result<i32> {
    let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
    // SAFETY: COM call on a live interface with valid out pointers.
    unsafe {
        com(
            acc.accLocation(&mut x, &mut y, &mut w, &mut h, &self_id()),
            "accLocation",
        )?
    };
    Ok(x)
}

fn expand(acc: &IAccessible) -> Result<()> {
    // SAFETY: COM call on a live interface. For a collapsed row the default action is
    // "Expand".
    unsafe { com(acc.accDoDefaultAction(&self_id()), "accDoDefaultAction") }
}

/// PAC's result tree inside a window.
pub struct ResultTree {
    hwnd: HWND,
    data_panel: IAccessible,
}

impl ResultTree {
    /// Opens the tree if `hwnd` is the TreeList control.
    pub fn open(hwnd: HWND) -> Result<Self> {
        let client = from_window(hwnd)?;
        let data_panel = children(&client)?
            .into_iter()
            .find(|c| name(c) == "Data Panel")
            .ok_or("window is not a TreeList (no Data Panel)")?;
        Ok(Self { hwnd, data_panel })
    }

    fn rows(&self) -> Result<Vec<IAccessible>> {
        children(&self.data_panel)
    }

    /// Scrolls by 3 rows (one wheel message); `down` selects the direction.
    fn wheel(&self, down: bool) -> Result<()> {
        let mut rect = RECT::default();
        // SAFETY: valid window handle and out pointer.
        unsafe { com(GetWindowRect(self.hwnd, &mut rect), "GetWindowRect")? };
        let (x, y) = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
        let delta: i16 = if down { -120 } else { 120 };
        let wparam = WPARAM((usize::from(delta as u16)) << 16);
        let lparam = LPARAM((((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF)) as isize);
        // SAFETY: posting a message to a window has no memory-safety requirements.
        unsafe {
            com(
                PostMessageW(Some(self.hwnd), WM_MOUSEWHEEL, wparam, lparam),
                "PostMessageW",
            )?
        };
        sleep(Duration::from_millis(40));
        Ok(())
    }

    /// Expands the nodes and returns all rows in display order with their depth.
    ///
    /// With `expand_only`, a row is expanded only if its path (names from the top-level
    /// section down) is in the set; other rows are read collapsed. Files with many findings
    /// have thousands of rows below the checks, and reading them dominates the run time.
    ///
    /// The cursor only moves down: expanding row `i` inserts its children after it, so the
    /// rows already read keep their indices.
    pub fn walk(&self, expand_only: Option<&HashSet<Vec<String>>>) -> Result<Vec<RawRow>> {
        let mut rows = self.rows()?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let limit = 20 * rows.len() + 1000;
        let mut wheels = 0;
        while state(&rows[0])? & STATE_INVISIBLE != 0 {
            self.wheel(false)?;
            wheels += 1;
            if wheels > limit {
                return Err("cannot scroll to the first row".into());
            }
        }

        let mut xs = Vec::new();
        // Indentations seen so far, sorted: a row's depth is the index of its own. Parents
        // come before their children, so every shallower level is already known.
        let mut levels: Vec<i32> = Vec::new();
        // Names from the top-level section down to the current row.
        let mut path: Vec<String> = Vec::new();
        let mut values = Vec::new();
        let mut i = 0;
        while i < rows.len() {
            let mut st = state(&rows[i])?;
            let mut scrolls = 0;
            while st & STATE_INVISIBLE != 0 {
                self.wheel(true)?;
                scrolls += 1;
                if scrolls > rows.len() + 10 {
                    return Err(format!("cannot scroll to row {i} of {}", rows.len()));
                }
                st = state(&rows[i])?;
            }
            let first_cell = children(&rows[i])?
                .into_iter()
                .next()
                .ok_or_else(|| format!("row {i} has no cells"))?;
            let x = location_x(&first_cell)?;
            if let Err(at) = levels.binary_search(&x) {
                levels.insert(at, x);
            }
            let depth = levels.binary_search(&x).unwrap_or(0);
            let v = value(&rows[i])?;
            path.truncate(depth);
            path.push(parse_value(&v)?.0);
            let wanted = expand_only.is_none_or(|p| p.contains(&path));
            if st & STATE_COLLAPSED != 0 && wanted {
                expand(&rows[i])?;
                sleep(Duration::from_millis(50));
                rows = self.rows()?;
                continue;
            }
            xs.push(x);
            values.push(v);
            i += 1;
        }

        Ok(depths_from_x(&xs)
            .into_iter()
            .zip(values)
            .map(|(depth, value)| RawRow { depth, value })
            .collect())
    }
}
