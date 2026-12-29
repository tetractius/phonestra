//! DeX windows across sessions (Phase 4b, D-023): which app tasks are on a session's display,
//! and how to bring them back after a reconnect or a transport switch.
//!
//! Measured on One UI 9 / Android 17 (S24 Ultra), sessions started with `vd_destroy_content=false`
//! (`S/Options.java:527`, `S/video/NewDisplayCapture.java:218-219`):
//! - DeX keeps each app window as a **child task of a `Desk` root task** on the display
//!   (`dumpsys activity activities`: `* Task{… #1423 name=Desk …}` with the apps' tasks under it),
//!   next to the home root task (DeX's launcher) and an empty `MinimizedDesk_<desk id>`. So the
//!   ids worth remembering are the **app tasks'** ids, not root task ids: the Desk dies with the
//!   display, the app tasks keep their ids.
//! - When the display goes away without a [`crate::session::Session::stop`] (Wi-Fi drop, crash,
//!   [`crate::session::Session::stop_keeping_windows`]), each app task becomes a fullscreen root
//!   task of its own on the phone's display 0, invisible, same id. No window-manager display is
//!   left behind (`dumpsys window displays`: display 0 only).
//! - **Sometimes DeX takes those tasks back by itself** when the next DeX display comes up: inside
//!   the new Desk, freeform, with their old bounds and z-order, within ~2 s of the session start,
//!   without any command (3 of 3 reconnects early in Phase 4b; never for a task brought to the
//!   front on the phone's own screen meanwhile). In 6 later reconnects it didn't, whatever the
//!   windows' age or `mirror_built_in_display` in between; the cause wasn't found. So the core
//!   doesn't rely on it.
//! - `am display move-stack <root task> <display>` doesn't help: it failed with "Unknown
//!   rootTaskId" for a task DeX had re-parented, and a fullscreen root task would land outside the
//!   Desk. `am stack move-task <task> <desk root> true` moves the task into the new Desk (on top,
//!   freeform; ~100–130 ms) and `am task resize <task> l t r b` puts back its old bounds
//!   (~100 ms). Moving the tasks bottom first restores the z-order. [`restore_script`] uses
//!   `cmd activity …`, which is what `am` runs (30 % faster).
//! - `cmd activity stack list` lists a root task's children **bottom first** (checked against
//!   `dumpsys activity activities`, which lists top first).
//!
//! Measured on One UI 8 / Android 16 (Galaxy S21 FE, 2026-12-29; D-029, FINDINGS §21):
//! - Our display never gets a `Desk`: the patched server only asks for desktop mode on Android 17
//!   (`third_party/scrcpy/scrcpy-5.0.1-pr7055.patch`, `contentModeSwitch`). DeX's launcher and
//!   taskbar come up, but every app opens full screen. [`freeform_script`] switches the display
//!   to freeform windowing (`cmd window set-display-windowing-mode -d <id> 5`); apps then open as
//!   DeX windows with title bars (move, resize, minimise, maximise, close), each its own root task.
//! - A lost display leaves its windows as fullscreen root tasks on display 0, as on Android 17.
//!   `cmd activity display move-stack <task> <display>` moves one onto the freeform display
//!   (freeform, ~80 ms), and `task resize` puts back its old bounds.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// The launcher's package: its home task and its desktop overview (`RecentsActivity`) are not
/// app windows.
const LAUNCHER_PACKAGE: &str = "com.sec.android.app.launcher";

/// One app window (task) on a session's display, as last seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowTask {
    /// The task's id (`taskId=` in `stack list`, `#id` in `dumpsys activity`). Stable while the
    /// task lives, also when it moves between displays.
    pub task_id: i32,
    /// The task's activity, `package/class` (for logs).
    pub component: String,
    /// The window's bounds on the display: left, top, right, bottom (freeform windows).
    pub bounds: Option<[i32; 4]>,
}

/// What [`crate::session::Session::restore_windows`] did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RestoreReport {
    /// The task ids asked for, bottom first.
    pub requested: Vec<i32>,
    /// Already on the new display without a command (DeX took them back by itself).
    pub restored_by_dex: Vec<i32>,
    /// Moved by the core (`stack move-task` into the Desk, then `task resize` to the old bounds).
    pub moved: Vec<i32>,
    /// No longer exist on the phone (closed meanwhile).
    pub gone: Vec<i32>,
    /// Still elsewhere after the move (the error is logged).
    pub failed: Vec<i32>,
    /// From the start of the restore until DeX's Desk existed on the display.
    pub desk_ms: u64,
    /// The whole restore.
    pub total_ms: u64,
}

impl RestoreReport {
    /// Every requested task that still exists is on the new display.
    pub fn complete(&self) -> bool {
        self.failed.is_empty()
    }
}

/// Parse `cmd activity stack list` (= `am stack list`): the app tasks on `display`, **bottom
/// first**. Lines: `RootTask id=<R> bounds=… displayId=<D> …`, then ` configuration={…
/// mActivityType=<type> …}`, then one `  taskId=<T>: <component> bounds=[l,t][r,b] …` per task.
/// Skips home root tasks, the launcher (its desktop overview) and placeholder tasks (`unknown`:
/// an empty Desk or MinimizedDesk lists itself that way).
pub(crate) fn window_tasks(stack_list: &str, display: u32) -> Vec<WindowTask> {
    let want = format!("displayId={display}");
    let mut on_display = false;
    let mut home = false;
    let mut out = Vec::new();
    for line in stack_list.lines() {
        let trimmed = line.trim_start();
        if line.starts_with("RootTask id=") {
            on_display = line.split_whitespace().any(|w| w == want);
            home = false;
        } else if trimmed.starts_with("configuration=") {
            home |= line.contains("mActivityType=home");
        } else if let Some(rest) = trimmed.strip_prefix("taskId=")
            && on_display
            && !home
            && let Some((id, more)) = rest.split_once(':')
            && let Ok(task_id) = id.trim().parse::<i32>()
        {
            let mut words = more.split_whitespace();
            let component = words.next().unwrap_or("").to_string();
            if component.is_empty() || component == "unknown" || component.starts_with(&format!("{LAUNCHER_PACKAGE}/")) {
                continue;
            }
            let bounds = words.find_map(|w| w.strip_prefix("bounds=")).and_then(parse_bounds);
            out.push(WindowTask { task_id, component, bounds });
        }
    }
    out
}

/// `[l,t][r,b]` → `[l, t, r, b]`.
fn parse_bounds(s: &str) -> Option<[i32; 4]> {
    let s = s.strip_prefix('[')?.strip_suffix(']')?;
    let (a, b) = s.split_once("][")?;
    let (l, t) = a.split_once(',')?;
    let (r, bottom) = b.split_once(',')?;
    Some([l.trim().parse().ok()?, t.trim().parse().ok()?, r.trim().parse().ok()?, bottom.trim().parse().ok()?])
}

/// Where the tasks are, from `dumpsys activity activities | grep -E '^Display #|\* Task\{'`
/// (`Display #<id> (activities from top to bottom):`, root tasks `  * Task{<hash> #<id> …}`,
/// their children `    * Task{…}`). Deeper `* Task{` lines (other sections of the dump) are
/// ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TaskMap {
    /// DeX's `Desk` root task on the display asked for.
    pub desk: Option<i32>,
    /// Every task id (root or child) on that display.
    pub on_display: HashSet<i32>,
    /// Every task id on any display.
    pub all: HashSet<i32>,
}

pub(crate) fn task_map(dump: &str, display: u32) -> TaskMap {
    let header = format!("Display #{display} ");
    let mut map = TaskMap::default();
    let mut ours = false;
    for line in dump.lines() {
        if line.starts_with("Display #") {
            ours = line.starts_with(&header);
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let Some(rest) = line.trim_start().strip_prefix("* Task{") else { continue };
        if indent != 2 && indent != 4 {
            continue;
        }
        let Some(id) = rest.split_whitespace().find_map(|w| w.strip_prefix('#')).and_then(|v| v.parse::<i32>().ok()) else { continue };
        map.all.insert(id);
        if ours {
            map.on_display.insert(id);
            if indent == 2 && rest.split_whitespace().any(|w| w == "name=Desk") {
                map.desk.get_or_insert(id);
            }
        }
    }
    map
}

/// Where a restore puts the earlier windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestoreInto {
    /// Android 17: into DeX's `Desk` root task on our display (`stack move-task`).
    Desk(i32),
    /// Android 16 (D-029): onto our freeform display itself, each window its own root task
    /// (`display move-stack`).
    Display(u32),
}

/// The shell commands that move `tasks` (bottom first, so the last one ends on top) `into` our
/// display and give each its remembered bounds, clamped to a `width`×`height` display. On a
/// freeform display a window without remembered bounds gets [`default_bounds`]: Android would keep
/// its phone-shaped bounds, partly off the display (measured).
pub(crate) fn restore_script(tasks: &[(i32, Option<[i32; 4]>)], into: RestoreInto, width: u32, height: u32) -> String {
    let mut parts = Vec::new();
    for &(id, bounds) in tasks {
        let bounds = match into {
            RestoreInto::Desk(desk) => {
                parts.push(format!("cmd activity stack move-task {id} {desk} true"));
                bounds
            }
            RestoreInto::Display(display) => {
                parts.push(format!("cmd activity display move-stack {id} {display}"));
                bounds.or_else(|| default_bounds(width, height))
            }
        };
        if let Some([l, t, r, b]) = bounds.and_then(|b| clamp_bounds(b, width, height)) {
            parts.push(format!("cmd activity task resize {id} {l} {t} {r} {b}"));
        }
    }
    parts.join("; ")
}

/// A window in the middle of a `width`×`height` display: half its width, three quarters of its
/// height (about what DeX gives a new window at 1920x1200).
pub(crate) fn default_bounds(width: u32, height: u32) -> Option<[i32; 4]> {
    let (w, h) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    let (ww, wh) = (w / 2, h * 3 / 4);
    let (l, t) = ((w - ww) / 2, (h - wh) / 2);
    Some([l, t, l + ww, t + wh])
}

/// The first Android version whose DeX gives our display a `Desk` (SDK 37, Android 17): the
/// patched server's `contentModeSwitch` condition (`third_party/scrcpy/scrcpy-5.0.1-pr7055.patch`).
pub(crate) const DESK_MIN_SDK: u32 = 37;

/// D-029: one `adb shell` that reads the phone's SDK level and, below [`DESK_MIN_SDK`], switches
/// `display` to freeform windowing (mode 5, `cmd window help`) and reads the mode back. Always
/// exits 0 ([`crate::adb::Adb::shell`] treats any other status as an error).
pub(crate) fn freeform_script(display: u32) -> String {
    format!(
        "sdk=$(getprop ro.build.version.sdk); echo \"sdk=$sdk\"; \
         if [ \"$sdk\" -lt {DESK_MIN_SDK} ] 2>/dev/null; then \
         cmd window set-display-windowing-mode -d {display} 5; cmd window get-display-windowing-mode -d {display}; fi; true"
    )
}

/// What [`freeform_script`] printed: the phone's SDK level (if it printed one) and whether the
/// display is now freeform (`display windowing mode=freeform for displayId=<id>`).
pub(crate) fn parse_freeform(out: &str) -> (Option<u32>, bool) {
    let sdk = out.lines().find_map(|l| l.trim().strip_prefix("sdk=")).and_then(|v| v.trim().parse().ok());
    let freeform = out.lines().any(|l| l.contains("windowing mode=freeform"));
    (sdk, freeform)
}

/// Fit `bounds` into a `width`×`height` display (shrink, then shift); `None` if degenerate.
pub(crate) fn clamp_bounds([l, t, r, b]: [i32; 4], width: u32, height: u32) -> Option<[i32; 4]> {
    let (dw, dh) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    let (w, h) = ((r - l).min(dw), (b - t).min(dh));
    if w <= 0 || h <= 0 {
        return None;
    }
    let l = l.clamp(0, dw - w);
    let t = t.clamp(0, dh - h);
    Some([l, t, l + w, t + h])
}

// ---- process-wide memory of window bounds ----------------------------------------------------
// A restore runs in a *new* session, which never saw the old windows. Every session's tracker
// records what it sees here (per phone, by `ro.serialno`), so a restore can put a window it has
// to move by itself back where it was. Bounded; lost when the process ends.

const MEMORY_PER_DEVICE: usize = 64;
static MEMORY: Mutex<Option<HashMap<String, Vec<WindowTask>>>> = Mutex::new(None);

pub(crate) fn remember(device_id: &str, tasks: &[WindowTask]) {
    let mut guard = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
    let list = guard.get_or_insert_with(HashMap::new).entry(device_id.to_string()).or_default();
    for t in tasks {
        list.retain(|old| old.task_id != t.task_id);
        list.push(t.clone());
    }
    if list.len() > MEMORY_PER_DEVICE {
        let excess = list.len() - MEMORY_PER_DEVICE;
        list.drain(..excess);
    }
}

pub(crate) fn remembered_bounds(device_id: &str, task_id: i32) -> Option<[i32; 4]> {
    let guard = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
    guard.as_ref()?.get(device_id)?.iter().rev().find(|t| t.task_id == task_id)?.bounds
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cmd activity stack list` on One UI 9 with three windows on display 105 (shortened).
    const STACKS: &str = "RootTask id=1423 bounds=[0,0][1920,1200] displayId=105 userId=0\n \
configuration={1.0 ?mcc0mnc winConfig={ mBounds=Rect(0, 0 - 1920, 1200) mWindowingMode=freeform mActivityType=undefined}}\n  \
taskId=1425: com.sec.android.app.popupcalculator/com.sec.android.app.popupcalculator.Calculator bounds=[1360,360][1850,1060] userId=0 visible=true topActivity=ComponentInfo{x/y}\n  \
taskId=1426: com.android.settings/com.android.settings.Settings bounds=[441,131][1479,911] userId=0 visible=true topActivity=ComponentInfo{x/y}\n  \
taskId=1427: phonestra.spike/phonestra.spike.PasteTestActivity bounds=[480,78][1440,1098] userId=0 visible=true topActivity=ComponentInfo{x/y}\n\
\n\
RootTask id=1421 bounds=[0,0][1920,1200] displayId=105 userId=0\n \
configuration={1.0 winConfig={ mWindowingMode=fullscreen mActivityType=home}}\n  \
taskId=1422: com.sec.android.app.launcher/com.honeyspace.dexservice.SecondaryLauncher bounds=[0,0][1920,1200] userId=0 visible=true\n\
\n\
RootTask id=1424 bounds=[0,0][1920,1200] displayId=105 userId=0\n \
configuration={1.0 winConfig={ mWindowingMode=freeform mActivityType=undefined}}\n  \
taskId=1424: unknown bounds=[0,0][1920,1200] userId=0 visible=false\n\
\n\
RootTask id=1430 bounds=[0,0][1920,1200] displayId=105 userId=0\n \
configuration={1.0 winConfig={ mWindowingMode=freeform mActivityType=standard}}\n  \
taskId=1430: com.sec.android.app.launcher/com.android.quickstep.RecentsActivity bounds=[0,0][1920,1200] userId=0\n\
\n\
RootTask id=1095 bounds=[0,0][1080,2340] displayId=0 userId=0\n \
configuration={1.0 winConfig={ mWindowingMode=fullscreen mActivityType=standard}}\n  \
taskId=1095: com.example.game/.Main bounds=[0,0][1080,2340] userId=0 visible=true\n";

    #[test]
    fn window_tasks_from_stack_list_bottom_first() {
        let tasks = window_tasks(STACKS, 105);
        assert_eq!(tasks.iter().map(|t| t.task_id).collect::<Vec<_>>(), vec![1425, 1426, 1427]);
        assert_eq!(tasks[0].component, "com.sec.android.app.popupcalculator/com.sec.android.app.popupcalculator.Calculator");
        assert_eq!(tasks[0].bounds, Some([1360, 360, 1850, 1060]));
        assert_eq!(tasks[2].bounds, Some([480, 78, 1440, 1098]));
        assert_eq!(window_tasks(STACKS, 0).iter().map(|t| t.task_id).collect::<Vec<_>>(), vec![1095]);
        assert!(window_tasks(STACKS, 10).is_empty(), "displayId=105 is not displayId=10");
        assert!(window_tasks("", 105).is_empty());
    }

    #[test]
    fn bounds_parse_and_clamp() {
        assert_eq!(parse_bounds("[1360,360][1850,1060]"), Some([1360, 360, 1850, 1060]));
        assert_eq!(parse_bounds("[-5,0][10,20]"), Some([-5, 0, 10, 20]));
        assert_eq!(parse_bounds("1360,360,1850,1060"), None);
        assert_eq!(parse_bounds("[1,2][3]"), None);
        assert_eq!(clamp_bounds([1360, 360, 1850, 1060], 1920, 1200), Some([1360, 360, 1850, 1060]), "fits: unchanged");
        assert_eq!(clamp_bounds([1360, 360, 1850, 1060], 1280, 720), Some([790, 20, 1280, 720]), "shifted onto a smaller display");
        assert_eq!(clamp_bounds([0, 0, 3000, 900], 1920, 1200), Some([0, 0, 1920, 900]), "shrunk");
        assert_eq!(clamp_bounds([-40, -10, 400, 300], 1920, 1200), Some([0, 0, 440, 310]));
        assert_eq!(clamp_bounds([10, 10, 10, 50], 1920, 1200), None);
    }

    #[test]
    fn task_map_finds_the_desk_and_every_task() {
        // `dumpsys activity activities | grep -E '^Display #|\* Task\{'` on One UI 9, plus a
        // deeper line from another section of the dump.
        let dump = "Display #108 (activities from top to bottom):\n  \
* Task{9c42971 #1438 name=Desk type=undefined U=0 visible=true mode=freeform sz=2}\n    \
* Task{8ea11aa #1427 type=standard A=10162:phonestra.spike U=0 rootTaskId=1438 visible=true}\n    \
* Task{3d6860d #1426 type=standard A=1000:com.android.settings.root U=0 rootTaskId=1438}\n  \
* Task{7113760 #1436 type=home U=0 visible=true}\n    \
* Task{4bacebf #1437 type=home I=com.sec.android.app.launcher/x U=0 rootTaskId=1436}\n  \
* Task{212e887 #1439 name=MinimizedDesk_1438 type=undefined U=0 visible=false}\n\
Display #0 (activities from top to bottom):\n  \
* Task{d401bf5 #1425 type=standard A=10340:com.sec.android.app.popupcalculator U=0 visible=false}\n      \
* Task{deadbee #9999 name=Desk type=undefined}\n";
        let m = task_map(dump, 108);
        assert_eq!(m.desk, Some(1438));
        assert_eq!(m.on_display, HashSet::from([1438, 1427, 1426, 1436, 1437, 1439]));
        assert!(m.all.contains(&1425) && !m.all.contains(&9999));
        let zero = task_map(dump, 0);
        assert_eq!(zero.desk, None);
        assert!(zero.on_display.contains(&1425));
        assert_eq!(task_map(dump, 7), TaskMap { all: m.all.clone(), ..TaskMap::default() });
    }

    #[test]
    fn restore_script_moves_bottom_first_and_resizes() {
        let s = restore_script(&[(1425, Some([1360, 360, 1850, 1060])), (1426, None)], RestoreInto::Desk(1438), 1920, 1200);
        assert_eq!(
            s,
            "cmd activity stack move-task 1425 1438 true; cmd activity task resize 1425 1360 360 1850 1060; cmd activity stack move-task 1426 1438 true"
        );
        assert_eq!(restore_script(&[], RestoreInto::Desk(1), 1920, 1200), "");
    }

    #[test]
    fn restore_script_on_a_freeform_display_moves_root_tasks_and_always_sizes_them() {
        let s = restore_script(&[(77588, Some([743, 65, 1703, 1085])), (77590, None)], RestoreInto::Display(9), 1920, 1200);
        assert_eq!(
            s,
            "cmd activity display move-stack 77588 9; cmd activity task resize 77588 743 65 1703 1085; \
             cmd activity display move-stack 77590 9; cmd activity task resize 77590 480 150 1440 1050"
        );
        assert_eq!(default_bounds(1920, 1200), Some([480, 150, 1440, 1050]));
        assert_eq!(default_bounds(1280, 720), Some([320, 90, 960, 630]));
    }

    #[test]
    fn freeform_only_below_android_17() {
        let s = freeform_script(9);
        assert!(s.contains("-lt 37 ]"), "{s}");
        assert!(s.contains("set-display-windowing-mode -d 9 5"), "{s}");
        assert!(s.ends_with("; true"), "always exits 0: {s}");
        // What One UI 8 printed (S21 FE), Android 17 (nothing after the sdk line), and junk.
        assert_eq!(parse_freeform("sdk=36\ndisplay windowing mode=freeform for displayId=9\n"), (Some(36), true));
        assert_eq!(parse_freeform("sdk=37\n"), (Some(37), false));
        assert_eq!(parse_freeform("sdk=36\nError: unknown command\n"), (Some(36), false));
        assert_eq!(parse_freeform(""), (None, false));
    }

    #[test]
    fn memory_keeps_the_latest_bounds_per_device() {
        let t = |id, l| WindowTask { task_id: id, component: "a/.B".into(), bounds: Some([l, 0, l + 100, 100]) };
        remember("R5CX00TEST01", &[t(1, 10), t(2, 20)]);
        remember("R5CX00TEST01", &[t(1, 30)]);
        remember("OTHER", &[t(1, 99)]);
        assert_eq!(remembered_bounds("R5CX00TEST01", 1), Some([30, 0, 130, 100]));
        assert_eq!(remembered_bounds("R5CX00TEST01", 2), Some([20, 0, 120, 100]));
        assert_eq!(remembered_bounds("R5CX00TEST01", 3), None);
        assert_eq!(remembered_bounds("nobody", 1), None);
        remember("BIG", &(0..100).map(|i| t(i, i)).collect::<Vec<_>>());
        assert_eq!(remembered_bounds("BIG", 0), None, "bounded");
        assert!(remembered_bounds("BIG", 99).is_some());
    }
}
