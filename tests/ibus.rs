use glib::{Object, prelude::*, translate::from_glib_full};
use std::{
    cell::RefCell,
    env,
    ffi::{CStr, c_char},
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
    rc::Rc,
    thread::sleep,
    time::{Duration, Instant},
};
type Ptr = *mut glib::gobject_ffi::GObject;
#[link(name = "libibus-1.0.so.5", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn ibus_init();
    fn ibus_get_address() -> *const c_char;
    fn ibus_bus_new() -> Ptr;
    fn ibus_bus_create_input_context(bus: Ptr, name: *const c_char) -> Ptr;
    fn ibus_bus_set_global_engine(bus: Ptr, name: *const c_char) -> i32;
    fn ibus_input_context_set_capabilities(ic: Ptr, caps: u32);
    fn ibus_input_context_focus_in(ic: Ptr);
    fn ibus_input_context_set_content_type(ic: Ptr, kind: u32, hints: u32);
    fn ibus_input_context_process_key_event(ic: Ptr, key: u32, code: u32, state: u32) -> i32;
    fn ibus_text_get_text(t: Ptr) -> *const c_char;
}
fn pump(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        while glib::MainContext::default().iteration(false) {}
        sleep(Duration::from_millis(1))
    }
}

fn exercise() {
    let (bus, ic): (Object, Object) = unsafe {
        ibus_init();
        assert_eq!(
            CStr::from_ptr(ibus_get_address()).to_str().unwrap(),
            env::var("IBUS_ADDRESS").unwrap()
        );
        let bus: Object = from_glib_full(ibus_bus_new());
        let ic = ibus_bus_create_input_context(bus.as_ptr(), c"qingyan-test".as_ptr());
        assert!(!ic.is_null());
        ibus_input_context_set_capabilities(ic, 63);
        ibus_input_context_focus_in(ic);
        (bus, from_glib_full(ic))
    };
    let commits = Rc::new(RefCell::new(Vec::new()));
    let out = commits.clone();
    ic.connect_local("commit-text", false, move |args| {
        let t = args[1].get::<Object>().unwrap();
        let s = unsafe { CStr::from_ptr(ibus_text_get_text(t.as_ptr())) };
        out.borrow_mut().push(s.to_str().unwrap().to_owned());
        None
    });
    assert_ne!(
        unsafe { ibus_bus_set_global_engine(bus.as_ptr(), c"qingyan".as_ptr()) },
        0
    );
    pump(150);
    let key = |k| unsafe {
        let handled = ibus_input_context_process_key_event(ic.as_ptr(), k, 0, 0);
        ibus_input_context_process_key_event(ic.as_ptr(), k, 0, 1 << 30);
        handled != 0
    };
    let field = |kind, hints| {
        unsafe { ibus_input_context_set_content_type(ic.as_ptr(), kind, hints) }
        pump(45)
    };
    for (kind, hints) in [(8, 0), (9, 0), (0, 2048), (0, 4096), (6, 0)] {
        field(kind, hints);
        assert!(!key(97));
        assert!(!key(0xffc5));
    }
    field(0, 0);
    for input in [
        "nihc ",
        "nihao ",
        "woysRustxpddma ",
        "shijian2",
        "shijian ",
        "nihao,",
        "nihoa ",
        "AbCd",
    ] {
        for ch in input.chars() {
            assert!(key(ch as u32))
        }
    }
    assert!(key(0xff0d));
    pump(80);
    assert_eq!(
        *commits.borrow(),
        [
            "你好",
            "你好",
            "我用 Rust 写代码",
            "事件",
            "事件",
            "你好，",
            "你好",
            "AbCd"
        ]
    );
    for (bracket, expected) in [(91, "你"), (93, "好")] {
        for ch in "nihao".chars() {
            assert!(key(ch as u32));
        }
        let before = commits.borrow().len();
        let press = |state| unsafe {
            ibus_input_context_process_key_event(ic.as_ptr(), bracket, 0, state) != 0
        };
        assert!(press(8));
        assert!(press(8));
        assert!(press(1 << 30));
        assert!(!press(8));
        press(1 << 30);
        pump(60);
        assert_eq!(&commits.borrow()[before..], &[expected]);
    }
    field(5, 0);
    for ch in "baidu.".chars() {
        assert!(key(ch as u32))
    }
    for ch in "com ".chars() {
        assert!(!key(ch as u32))
    }
    pump(60);
    assert_eq!(commits.borrow().last().unwrap(), "baidu.");
}

#[test]
fn isolated_ime() {
    if let Ok(root) = env::var("QINGYAN_BUS_TEST") {
        assert_eq!(
            env::var("IBUS_ADDRESS").unwrap(),
            format!("unix:path={root}/bus")
        );
        let mut proc = Command::new("ibus-daemon")
            .args([
                "--single",
                "--emoji-extension=disable",
                "--panel=disable",
                "--cache=none",
            ])
            .arg(format!("--address=unix:path={root}/bus"))
            .spawn()
            .unwrap();
        for _ in 0..80 {
            if Path::new(&root).join("bus").exists() {
                break;
            }
            sleep(Duration::from_millis(25))
        }
        let run = std::panic::catch_unwind(exercise);
        let _ = proc.kill();
        let _ = proc.wait();
        run.unwrap();
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    let bin = env!("CARGO_BIN_EXE_qingyan");
    let xml = include_str!("../assets/component.xml.in")
        .replace("@ROOT@/qingyan", bin)
        .replace("@ROOT@", root.to_str().unwrap());
    let components = root.join("components");
    fs::create_dir(&components).unwrap();
    fs::write(components.join("qingyan.xml"), xml).unwrap();
    let fake = root.join("pw-record");
    fs::write(&fake, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(fake, fs::Permissions::from_mode(0o700)).unwrap();
    let status = Command::new("dbus-run-session")
        .arg("--")
        .arg(env::current_exe().unwrap())
        .args(["--exact", "isolated_ime"])
        .envs(
            [
                "XDG_CONFIG_HOME",
                "XDG_CACHE_HOME",
                "XDG_DATA_HOME",
                "XDG_RUNTIME_DIR",
                "HOME",
                "QINGYAN_BUS_TEST",
            ]
            .map(|key| (key, root)),
        )
        .env("GIO_USE_VFS", "local")
        .env("GSETTINGS_BACKEND", "memory")
        .env("DISPLAY", ":197")
        .env("WAYLAND_DISPLAY", "wayland-test")
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .env("QINGYAN_ISOLATED_TEST", "1")
        .env("IBUS_COMPONENT_PATH", components)
        .env("IBUS_ADDRESS", format!("unix:path={}/bus", root.display()))
        .status()
        .unwrap();
    assert!(status.success());
}
