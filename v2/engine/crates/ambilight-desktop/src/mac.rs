//! macOS session, display, audio and now-playing probes.
//! Compiled only for `target_os = "macos"`.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Once;

#[macro_use]
extern crate objc;

use block::ConcreteBlock;
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_graphics::display::CGDisplay;
use objc::runtime::{Object, BOOL, YES};
use objc::{class, msg_send, sel, sel_impl};

#[link(name = "Foundation", kind = "framework")]
extern "C" {}
#[link(name = "AppKit", kind = "framework")]
extern "C" {}

static SLEEPING: AtomicBool = AtomicBool::new(false);
static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);
static PEAK_BITS: AtomicU32 = AtomicU32::new(0);
static KERNEL_PORT: AtomicU32 = AtomicU32::new(0);
static WATCH: Once = Once::new();
static TAP_READY: AtomicBool = AtomicBool::new(false);

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGSessionCopyCurrentDictionary() -> *const c_void;
    fn CGDisplayIsAsleep(display: u32) -> u8;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: *const c_void);
    fn CFArrayGetCount(arr: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(arr: *const c_void, idx: isize) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external: u8,
    ) -> *const c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopRun();
    static kCFRunLoopDefaultMode: *const c_void;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IORegisterForSystemPower(
        refcon: *mut c_void,
        port: *mut *mut c_void,
        callback: extern "C" fn(*mut c_void, u32, u32, *mut c_void),
        notifier: *mut u32,
    ) -> u32;
    fn IONotificationPortGetRunLoopSource(port: *mut c_void) -> *mut c_void;
    fn IOAllowPowerChange(kernel_port: u32, notification_id: isize);
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioHardwareCreateProcessTap(desc: *mut c_void, tap_id: *mut u32) -> i32;
    fn AudioDeviceCreateIOProcID(
        device: u32,
        proc: extern "C" fn(
            u32,
            *const c_void,
            *const AudioBufferList,
            *const c_void,
            *mut AudioBufferList,
            *const c_void,
            *mut c_void,
        ) -> i32,
        client: *mut c_void,
        out_id: *mut *mut c_void,
    ) -> i32;
    fn AudioDeviceStart(device: u32, proc_id: *mut c_void) -> i32;
    fn AudioObjectGetPropertyData(
        id: u32,
        addr: *const AudioObjectPropertyAddress,
        qual_size: u32,
        qual: *const c_void,
        io_size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

#[repr(C)]
struct AudioObjectPropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

#[repr(C)]
struct AudioBuffer {
    channels: u32,
    byte_size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    count: u32,
    buffers: [AudioBuffer; 1],
}

const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1;
const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP: u32 = 16;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_IO_MESSAGE_CAN_SYSTEM_SLEEP: u32 = 0xE000_0270;
const K_IO_MESSAGE_SYSTEM_WILL_SLEEP: u32 = 0xE000_0280;
const K_IO_MESSAGE_SYSTEM_HAS_POWERED_ON: u32 = 0xE000_0300;

pub fn start_watch() {
    WATCH.call_once(|| {
        std::thread::Builder::new()
            .name("al-mac-power".into())
            .spawn(power_loop)
            .ok();
        std::thread::Builder::new()
            .name("al-mac-audio".into())
            .spawn(|| {
                let _ = start_process_tap();
                loop {
                    if !TAP_READY.load(Ordering::SeqCst) {
                        let peak = fallback_peak().unwrap_or(0.0);
                        PEAK_BITS.store(peak.to_bits(), Ordering::SeqCst);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
            })
            .ok();
    });
}

pub fn session_locked() -> bool {
    unsafe {
        let dict = CGSessionCopyCurrentDictionary();
        if dict.is_null() {
            return false;
        }
        let key = cfstr("CGSSessionScreenIsLocked");
        let val = CFDictionaryGetValue(dict, key);
        let locked = if val.is_null() {
            false
        } else {
            CFBoolean::wrap_under_get_rule(val as _).into()
        };
        CFRelease(key);
        CFRelease(dict);
        locked
    }
}

pub fn display_off() -> bool {
    DISPLAY_OFF.load(Ordering::SeqCst) || unsafe { CGDisplayIsAsleep(CGDisplay::main().id) != 0 }
}

pub fn sleeping() -> bool {
    SLEEPING.load(Ordering::SeqCst)
}

pub fn audio_peak() -> f32 {
    start_watch();
    f32::from_bits(PEAK_BITS.load(Ordering::SeqCst))
}

pub fn now_playing() -> (bool, bool) {
    media_remote_now_playing().unwrap_or((false, false))
}

pub fn foreground_fullscreen() -> bool {
    unsafe { fullscreen_from_window_list() }
}

fn cfstr(s: &str) -> *const c_void {
    unsafe {
        CFStringCreateWithBytes(
            std::ptr::null(),
            s.as_ptr(),
            s.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    }
}

fn power_loop() {
    unsafe {
        let mut port: *mut c_void = std::ptr::null_mut();
        let mut notifier = 0u32;
        let kernel = IORegisterForSystemPower(std::ptr::null_mut(), &mut port, power_cb, &mut notifier);
        KERNEL_PORT.store(kernel, Ordering::SeqCst);
        if kernel == 0 || port.is_null() {
            loop {
                DISPLAY_OFF.store(CGDisplayIsAsleep(CGDisplay::main().id) != 0, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
        let src = IONotificationPortGetRunLoopSource(port);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), src, kCFRunLoopDefaultMode);
        CFRunLoopRun();
    }
}

extern "C" fn power_cb(_refcon: *mut c_void, _service: u32, message: u32, argument: *mut c_void) {
    match message {
        K_IO_MESSAGE_CAN_SYSTEM_SLEEP | K_IO_MESSAGE_SYSTEM_WILL_SLEEP => {
            SLEEPING.store(true, Ordering::SeqCst);
            let port = KERNEL_PORT.load(Ordering::SeqCst);
            unsafe { IOAllowPowerChange(port, argument as isize) };
        }
        K_IO_MESSAGE_SYSTEM_HAS_POWERED_ON => {
            SLEEPING.store(false, Ordering::SeqCst);
        }
        _ => {}
    }
}

unsafe fn fullscreen_from_window_list() -> bool {
    let list = CGWindowListCopyWindowInfo(
        K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP,
        0,
    );
    if list.is_null() {
        return false;
    }
    let count = CFArrayGetCount(list);
    let bounds_key = cfstr("kCGWindowBounds");
    let layer_key = cfstr("kCGWindowLayer");
    let width_key = cfstr("Width");
    let height_key = cfstr("Height");
    let mut found = false;
    for i in 0..count {
        let dict = CFArrayGetValueAtIndex(list, i);
        if dict.is_null() {
            continue;
        }
        if dict_i32(dict, layer_key).unwrap_or(0) != 0 {
            continue;
        }
        let bounds_ref = CFDictionaryGetValue(dict, bounds_key);
        if bounds_ref.is_null() {
            continue;
        }
        let w = dict_f64(bounds_ref, width_key).unwrap_or(0.0);
        let h = dict_f64(bounds_ref, height_key).unwrap_or(0.0);
        let main = CGDisplay::main().bounds();
        found = w >= main.size.width - 2.0 && h >= main.size.height - 2.0;
        break;
    }
    CFRelease(bounds_key);
    CFRelease(layer_key);
    CFRelease(width_key);
    CFRelease(height_key);
    CFRelease(list);
    found
}

unsafe fn dict_i32(dict: *const c_void, key: *const c_void) -> Option<i32> {
    let val = CFDictionaryGetValue(dict, key);
    if val.is_null() {
        return None;
    }
    CFNumber::wrap_under_get_rule(val as _).to_i32()
}

unsafe fn dict_f64(dict: *const c_void, key: *const c_void) -> Option<f64> {
    let val = CFDictionaryGetValue(dict, key);
    if val.is_null() {
        return None;
    }
    CFNumber::wrap_under_get_rule(val as _).to_f64()
}

fn start_process_tap() -> Option<()> {
    unsafe {
        let cls = class!(CATapDescription);
        let alloc: *mut Object = msg_send![cls, alloc];
        let empty: *mut Object = msg_send![class!(NSArray), array];
        let desc: *mut Object = msg_send![alloc, initStereoGlobalTapButExcludeProcesses: empty];
        if desc.is_null() {
            return None;
        }
        let _: () = msg_send![desc, setPrivate: YES];
        let mut tap_id = 0u32;
        if AudioHardwareCreateProcessTap(desc as *mut c_void, &mut tap_id) != 0 || tap_id == 0 {
            return None;
        }
        let mut proc_id: *mut c_void = std::ptr::null_mut();
        if AudioDeviceCreateIOProcID(tap_id, tap_ioproc, std::ptr::null_mut(), &mut proc_id) != 0 {
            return None;
        }
        if AudioDeviceStart(tap_id, proc_id) != 0 {
            return None;
        }
        TAP_READY.store(true, Ordering::SeqCst);
        Some(())
    }
}

extern "C" fn tap_ioproc(
    _device: u32,
    _now: *const c_void,
    input: *const AudioBufferList,
    _in_time: *const c_void,
    _output: *mut AudioBufferList,
    _out_time: *const c_void,
    _client: *mut c_void,
) -> i32 {
    if input.is_null() {
        return 0;
    }
    unsafe {
        let list = &*input;
        let mut peak = 0f32;
        let n = list.count.max(1) as usize;
        for i in 0..n {
            let buf = &*list.buffers.as_ptr().add(i);
            if buf.data.is_null() || buf.byte_size < 4 {
                continue;
            }
            let samples = buf.byte_size as usize / 4;
            let ptr = buf.data as *const f32;
            for s in 0..samples {
                peak = peak.max((*ptr.add(s)).abs());
            }
        }
        PEAK_BITS.store(peak.clamp(0.0, 1.0).to_bits(), Ordering::SeqCst);
    }
    0
}

fn fallback_peak() -> Option<f32> {
    let running = default_output_running()?;
    if !running {
        return Some(0.0);
    }
    Some(output_volume().unwrap_or(0.35).clamp(0.05, 1.0))
}

fn default_output_running() -> Option<bool> {
    audio_u32_prop(b"gone").map(|v| v != 0)
}

fn output_volume() -> Option<f32> {
    audio_f32_prop(b"volm")
}

fn default_output_device() -> Option<u32> {
    audio_object_u32(1, b"dOut", b"glob")
}

fn audio_object_u32(object: u32, selector: &[u8; 4], scope: &[u8; 4]) -> Option<u32> {
    let addr = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*selector),
        scope: u32::from_be_bytes(*scope),
        element: 0,
    };
    let mut value = 0u32;
    let mut size = 4u32;
    let st = unsafe {
        AudioObjectGetPropertyData(
            object,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            &mut value as *mut u32 as *mut c_void,
        )
    };
    if st == 0 {
        Some(value)
    } else {
        None
    }
}

fn audio_u32_prop(selector: &[u8; 4]) -> Option<u32> {
    let dev = default_output_device()?;
    audio_object_u32(dev, selector, b"glob")
}

fn audio_f32_prop(selector: &[u8; 4]) -> Option<f32> {
    let dev = default_output_device()?;
    let addr = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*selector),
        scope: u32::from_be_bytes(*b"outp"),
        element: 0,
    };
    let mut value = 0f32;
    let mut size = 4u32;
    let st = unsafe {
        AudioObjectGetPropertyData(
            dev,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            &mut value as *mut f32 as *mut c_void,
        )
    };
    if st == 0 {
        Some(value)
    } else {
        None
    }
}

fn media_remote_now_playing() -> Option<(bool, bool)> {
    unsafe {
        let handle = libc_dlopen(
            b"/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote\0".as_ptr(),
        );
        if handle.is_null() {
            return None;
        }
        let playing_sym = libc_dlsym(
            handle,
            b"MRMediaRemoteGetNowPlayingApplicationIsPlaying\0".as_ptr(),
        );
        let info_sym = libc_dlsym(handle, b"MRMediaRemoteGetNowPlayingInfo\0".as_ptr());
        if playing_sym.is_null() || info_sym.is_null() {
            return None;
        }
        media_remote_sync(playing_sym, info_sym)
    }
}

fn media_remote_sync(playing_sym: *mut c_void, info_sym: *mut c_void) -> Option<(bool, bool)> {
    #[link(name = "System", kind = "dylib")]
    extern "C" {
        fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
        fn dispatch_semaphore_create(value: isize) -> *mut c_void;
        fn dispatch_semaphore_wait(sema: *mut c_void, timeout: u64) -> isize;
        fn dispatch_semaphore_signal(sema: *mut c_void) -> isize;
        fn dispatch_time(when: u64, delta: i64) -> u64;
    }
    type PlayingFn = unsafe extern "C" fn(*mut c_void, *mut c_void);
    type InfoFn = unsafe extern "C" fn(*mut c_void, *mut c_void);

    static PLAYING: AtomicBool = AtomicBool::new(false);
    static VIDEO: AtomicBool = AtomicBool::new(false);

    unsafe {
        let queue = dispatch_get_global_queue(0, 0);
        let sema = dispatch_semaphore_create(0);
        let playing_block = ConcreteBlock::new(move |playing: BOOL| {
            PLAYING.store(playing == YES, Ordering::SeqCst);
            dispatch_semaphore_signal(sema);
        })
        .copy();
        let info_sema = dispatch_semaphore_create(0);
        let info_block = ConcreteBlock::new(move |info: *const c_void| {
            let mut video = false;
            if !info.is_null() {
                let key = cfstr("kMRMediaRemoteNowPlayingInfoMediaType");
                let val = CFDictionaryGetValue(info, key);
                if !val.is_null() {
                    if let Some(n) = CFNumber::wrap_under_get_rule(val as _).to_i32() {
                        video = n == 2;
                    }
                }
                CFRelease(key);
            }
            VIDEO.store(video, Ordering::SeqCst);
            dispatch_semaphore_signal(info_sema);
        })
        .copy();
        let playing_fn: PlayingFn = std::mem::transmute(playing_sym);
        let info_fn: InfoFn = std::mem::transmute(info_sym);
        playing_fn(queue, &*playing_block as *const _ as *mut c_void);
        info_fn(queue, &*info_block as *const _ as *mut c_void);
        let timeout = dispatch_time(0, 200_000_000);
        let _ = dispatch_semaphore_wait(sema, timeout);
        let _ = dispatch_semaphore_wait(info_sema, timeout);
        CFRelease(sema);
        CFRelease(info_sema);
        Some((PLAYING.load(Ordering::SeqCst), VIDEO.load(Ordering::SeqCst)))
    }
}

unsafe fn libc_dlopen(path: *const u8) -> *mut c_void {
    extern "C" {
        fn dlopen(path: *const i8, mode: i32) -> *mut c_void;
    }
    dlopen(path as *const i8, 1)
}

unsafe fn libc_dlsym(handle: *mut c_void, name: *const u8) -> *mut c_void {
    extern "C" {
        fn dlsym(handle: *mut c_void, name: *const i8) -> *mut c_void;
    }
    dlsym(handle, name as *const i8)
}

#[allow(dead_code)]
fn _keep_cf() {
    let _: Option<CFDictionary<CFString, CFType>> = None;
}
