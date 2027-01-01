//! Un point de 2 pixels presque transparent dans un coin, repeint sans arrêt : Windows recompose l'écran à chaque
//! rafraîchissement, ce qui donne des images à capturer sans rien montrer.
use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub struct Point(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

impl Point {
    pub fn new() -> Self {
        let fin = Arc::new(AtomicBool::new(false));
        let f = fin.clone();
        Point(fin, Some(std::thread::spawn(move || unsafe {
            let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
            let Ok(h) = CreateWindowExW(style, w!("Static"), None, WS_POPUP, 0, 0, 2, 2, None, None, None, None) else { return };
            let mut a = 1u8;
            _ = SetLayeredWindowAttributes(h, COLORREF(0), a, LWA_ALPHA);
            _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            while !f.load(Relaxed) {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                a = 3 - a;
                _ = SetLayeredWindowAttributes(h, COLORREF(0), a, LWA_ALPHA);
                _ = DwmFlush();
            }
            _ = DestroyWindow(h);
        })))
    }
}

impl Drop for Point {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
        _ = self.1.take().map(|f| f.join());
    }
}
