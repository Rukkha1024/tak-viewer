//! Private CGL, EGL or never-shown WGL context for renderer tests. No swap.
#[cfg(target_os = "linux")]
mod egl;
use super::gpu::Target;
use eframe::{
    egui, egui_glow,
    glow::{self, HasContext},
};
use std::{
    ffi::{c_void, CString},
    ptr,
    sync::Arc,
};

#[cfg(target_os = "macos")]
#[link(name = "OpenGL", kind = "framework")]
extern "C" {
    fn CGLChoosePixelFormat(
        attributes: *const i32,
        format: *mut *mut c_void,
        count: *mut i32,
    ) -> i32;
    fn CGLCreateContext(format: *mut c_void, share: *mut c_void, context: *mut *mut c_void) -> i32;
    fn CGLReleasePixelFormat(format: *mut c_void);
    fn CGLSetCurrentContext(context: *mut c_void) -> i32;
    fn CGLReleaseContext(context: *mut c_void);
}

/// Released on the thread that made it, also when a later step of opening fails.
#[cfg(target_os = "macos")]
struct Cgl(*mut c_void);

#[cfg(target_os = "macos")]
impl Drop for Cgl {
    fn drop(&mut self) {
        // SAFETY: made in `Context::create` and released only here. The target and other GL
        // objects go with it.
        unsafe {
            CGLSetCurrentContext(ptr::null_mut());
            CGLReleaseContext(self.0);
        }
    }
}

pub(crate) struct Context {
    #[cfg(windows)]
    _native: wgl::Native,
    #[cfg(target_os = "linux")]
    _native: egl::Native,
    #[cfg(target_os = "macos")]
    _native: Cgl,
    pub gl: Arc<glow::Context>,
    pub(crate) painter: egui_glow::Painter,
    target: Target,
    size: [usize; 2],
}

impl Context {
    #[cfg(target_os = "macos")]
    unsafe fn create() -> Result<(Cgl, glow::Context), String> {
        // SAFETY: CGL fills the out pointers, which are checked before use. The format is released once,
        // the context by its owner.
        unsafe {
            let mut native = ptr::null_mut();
            let mut format = ptr::null_mut();
            let mut count = 0;
            // kCGLPFAOpenGLProfile = 99, kCGLOGLPVersion_3_2_Core = 0x3200.
            let error = CGLChoosePixelFormat([99, 0x3200, 0].as_ptr(), &mut format, &mut count);
            if error != 0 || format.is_null() {
                return Err(format!("CGL pixel format {error}"));
            }
            let error = CGLCreateContext(format, ptr::null_mut(), &mut native);
            CGLReleasePixelFormat(format);
            if error != 0 || native.is_null() {
                return Err(format!("CGL context {error}"));
            }
            let native = Cgl(native);
            let error = CGLSetCurrentContext(native.0);
            if error != 0 {
                return Err(format!("CGL current {error}"));
            }
            let gl = glow::Context::from_loader_function(|name| {
                let name = CString::new(name).unwrap();
                libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()).cast()
            });
            Ok((native, gl))
        }
    }
    pub fn new(size: [usize; 2]) -> Result<Self, String> {
        Self::sharing(size, None)
    }
    pub(super) fn sharing(size: [usize; 2], _share: Option<Share>) -> Result<Self, String> {
        // SAFETY: the new context is current on this thread, and everything below is made in it.
        unsafe {
            #[cfg(target_os = "macos")]
            let (native, gl) = Self::create()?;
            #[cfg(windows)]
            let (native, gl) = wgl::Native::new(_share)?;
            #[cfg(target_os = "linux")]
            let (native, gl) = egl::Native::new()?;
            let gl = Arc::new(gl);
            let painter =
                egui_glow::Painter::new(gl.clone(), "", None, false).map_err(|e| e.to_string())?;
            let mut target = Target::new(&gl)?;
            if !target.bind(&gl, size.map(|v| v as i32)) {
                return Err("Offscreen framebuffer incomplete".into());
            }
            println!(
                "OpenGL {} / {}",
                gl.get_parameter_string(glow::VERSION),
                gl.get_parameter_string(glow::RENDERER)
            );
            Ok(Self {
                _native: native,
                gl,
                painter,
                target,
                size,
            })
        }
    }
    pub fn draw(&mut self, ctx: &egui::Context, output: egui::FullOutput) {
        // SAFETY: a caller keeps one context per thread, so the one made in `sharing` is still current.
        unsafe {
            self.target.bind(&self.gl, self.size.map(|v| v as i32));
            self.gl.disable(glow::SCISSOR_TEST);
            self.gl.clear_color(0., 0., 0., 1.);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        self.painter.paint_and_update_textures(
            self.size.map(|v| v as u32),
            output.pixels_per_point,
            &primitives,
            &output.textures_delta,
        );
        // SAFETY: as above.
        unsafe {
            self.gl.finish();
        }
    }
    pub fn image(&self) -> egui::ColorImage {
        let [w, h] = self.size;
        let mut bytes = vec![0; w * h * 4];
        // SAFETY: as in `draw`. The buffer has room for four bytes per pixel of the target.
        unsafe {
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.target.fbo));
            self.gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(&mut bytes),
            );
        }
        let mut flipped = Vec::with_capacity(bytes.len());
        for row in bytes.chunks_exact(w * 4).rev() {
            flipped.extend_from_slice(row);
        }
        egui::ColorImage::from_rgba_premultiplied(self.size, &flipped)
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        self.painter.destroy();
        // SAFETY: the context is still current, `_native` releases it after this.
        #[cfg(windows)]
        unsafe {
            // The share group can outlive this scratch framebuffer.
            self.gl.delete_texture(self.target.color);
            self.gl.delete_renderbuffer(self.target.depth);
            self.gl.delete_framebuffer(self.target.fbo);
        }
    }
}

#[cfg(windows)]
pub(super) use wgl::{current, Connection, Share, LEFT};
#[cfg(windows)]
pub(super) fn enter_driver() {
    // This is the first WGL call on this thread. Keep no window or context
    // and allocate no model data until an actual request passes the timer test.
    // SAFETY: so no other context is current here.
    unsafe { drop(wgl::Native::new(None)); }
}
#[cfg(not(windows))]
type Share = ();

#[cfg(windows)]
mod wgl {
    use super::*;
    use std::sync::mpsc::{self, Receiver, Sender};
    #[test]
    fn sharing_never_waits_for_the_prepare_thread_or_for_shutdown() {
        let (link, worker) = connection(1, 1, egui::Context::default());
        for _ in 0..300 {
            assert!(link.poll().is_none());
        }
        drop(link);
        assert!(worker.done.recv().is_err());
        let (link, worker) = connection(1, 1, egui::Context::default());
        drop(worker);
        assert_eq!(link.poll(), Some(false), "another body took the turn");
    }
    use windows_sys::Win32::{
        Graphics::Gdi::{GetDC, ReleaseDC},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, UnregisterClassW,
            CS_OWNDC, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    };

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
        fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    }
    #[link(name = "opengl32")]
    extern "system" {
        fn wglGetCurrentContext() -> isize;
        fn wglGetCurrentDC() -> isize;
        fn wglShareLists(source: isize, empty: isize) -> i32;
        fn wglCreateContext(dc: isize) -> isize;
        fn wglMakeCurrent(dc: isize, rc: isize) -> i32;
        fn wglDeleteContext(rc: isize) -> i32;
        fn wglGetProcAddress(name: *const u8) -> *const c_void;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn ChoosePixelFormat(dc: isize, format: *const PixelFormat) -> i32;
        fn GetPixelFormat(dc: isize) -> i32;
        fn SetPixelFormat(dc: isize, index: i32, format: *const PixelFormat) -> i32;
    }

    /// The window did not answer in time.
    pub(crate) const LEFT: &str = "View retired";

    pub(crate) struct Connection {
        context: isize,
        ready: Receiver<isize>,
        done: Sender<bool>,
    }

    pub(crate) struct Share {
        format: i32,
        ready: Sender<isize>,
        done: Receiver<bool>,
        wake: egui::Context,
    }

    fn connection(context: isize, format: i32, wake: egui::Context) -> (Connection, Share) {
        let (send, ready) = mpsc::channel();
        let (reply, done) = mpsc::channel();
        (Connection { context, ready, done: reply }, Share { format, ready: send, done, wake })
    }

    impl Connection {
        // WGL refuses sharing from a thread other than the one owning the
        // current source. The worker retains the unused RC until our reply.
        /// None while the worker's context is not there. False when it never comes. After true the worker goes on.
        pub(crate) fn poll(&self) -> Option<bool> {
            match self.ready.try_recv() {
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(false),
                Ok(empty) => {
                    // SAFETY: plain handles. The worker keeps `empty` alive until the reply below.
                    let ok = unsafe {
                        wglGetCurrentContext() == self.context && wglShareLists(self.context, empty) != 0
                    };
                    let _ = self.done.send(ok);
                    Some(true)
                }
            }
        }
    }

    pub(crate) fn current(wake: egui::Context) -> Option<(Connection, Share)> {
        // SAFETY: only asks for the handles of this thread, 0 without a context.
        unsafe {
            let context = wglGetCurrentContext();
            let format = GetPixelFormat(wglGetCurrentDC());
            (context != 0 && format > 0).then(|| connection(context, format, wake))
        }
    }

    // PIXELFORMATDESCRIPTOR. The window itself never receives a frame.
    #[repr(C)]
    struct PixelFormat {
        size: u16,
        version: u16,
        flags: u32,
        rgba: u8,
        color_bits: u8,
        channels: [u8; 18],
        masks: [u32; 3],
    }

    pub(super) struct Native {
        class: u16,
        window: isize,
        dc: isize,
        rc: isize,
    }

    // No display driver on some test hosts. Use the application's own Mesa
    // library before the first delayed WGL call, keeping all draw assertions.
    #[cfg(test)]
    unsafe fn test_pixel_format(dc: isize, format: &PixelFormat) -> Result<bool, String> {
        static MESA: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
        MESA.get_or_init(crate::platform::cpu_graphics::load).clone()?;
        let name: Vec<u16> = "opengl32.dll\0".encode_utf16().collect();
        let library = GetModuleHandleW(name.as_ptr());
        let choose = GetProcAddress(library, b"wglChoosePixelFormat\0".as_ptr());
        let set = GetProcAddress(library, b"wglSetPixelFormat\0".as_ptr());
        if choose.is_null() || set.is_null() { return Err("Mesa WGL formats unavailable".into()); }
        // SAFETY: Mesa exports the WGL counterparts of the two GDI functions
        // with the same ABI. The library remains loaded throughout the tests.
        let choose: unsafe extern "system" fn(isize, *const PixelFormat) -> i32 = std::mem::transmute(choose);
        let set: unsafe extern "system" fn(isize, i32, *const PixelFormat) -> i32 = std::mem::transmute(set);
        let index = choose(dc, format);
        Ok(index != 0 && set(dc, index, format) != 0)
    }

    impl Native {
        /// # Safety
        /// The new context becomes the current one of this thread. No other may be in use on it.
        pub unsafe fn new(share: Option<Share>) -> Result<(Self, glow::Context), String> {
            // WGL picks a display from the private DC. Never change display preferences.
            let (x, y) = match std::env::var("TAK_ANATOMY_PROBE_ORIGIN") {
                Ok(s) => s.split_once(',')
                    .and_then(|(x, y)| Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?)))
                    .ok_or("Expected TAK_ANATOMY_PROBE_ORIGIN=x,y")?,
                Err(_) => (0, 0),
            };
            let module = GetModuleHandleW(ptr::null());
            let name: Vec<u16> = format!("AtlasOffscreen{:?}\0", std::thread::current().id()).encode_utf16().collect();
            let class = RegisterClassW(&WNDCLASSW {
                style: CS_OWNDC,
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: module,
                lpszClassName: name.as_ptr(),
                ..std::mem::zeroed()
            });
            if class == 0 {
                return Err(format!("WGL class: {}", std::io::Error::last_os_error()));
            }
            // No WS_VISIBLE, ShowWindow, activation, event loop, swap or screen DC.
            let mut native = Self { class, window: 0, dc: 0, rc: 0 };
            native.window = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, name.as_ptr(), ptr::null(), WS_POPUP,
                x, y, 1, 1, 0, 0, module, ptr::null(),
            );
            if native.window == 0 {
                return Err(format!("WGL window: {}", std::io::Error::last_os_error()));
            }
            let dc = GetDC(native.window);
            native.dc = dc;
            if dc == 0 {
                return Err("No private WGL device context".into());
            }
            let format = PixelFormat {
                size: std::mem::size_of::<PixelFormat>() as u16, version: 1,
                flags: 0x04 | 0x20 | 1, // draw to window, OpenGL, double buffer
                rgba: 0, color_bits: 32, channels: [0; 18], masks: [0; 3],
            };
            let index = share.as_ref().map_or_else(|| ChoosePixelFormat(dc, &format), |s| s.format);
            let configured = index != 0 && SetPixelFormat(dc, index, &format) != 0;
            #[cfg(test)]
            let configured = configured || (share.is_none() && test_pixel_format(dc, &format)?);
            if !configured {
                return Err("WGL pixel format unavailable".into());
            }
            native.rc = wglCreateContext(dc);
            if native.rc == 0 {
                return Err(format!("No private WGL context: {}", std::io::Error::last_os_error()));
            }
            if let Some(link) = share {
                link.ready.send(native.rc).map_err(|_| LEFT)?;
                link.wake.request_repaint();
                // A body that is no longer painted never answers. Others wait for this thread.
                match link.done.recv_timeout(std::time::Duration::from_secs(2)) {
                    Ok(true) => {}
                    Ok(false) => return Err("WGL object sharing unavailable".into()),
                    Err(_) => return Err(LEFT.into()),
                }
            }
            if wglMakeCurrent(dc, native.rc) == 0 {
                return Err(format!("No current WGL context: {}", std::io::Error::last_os_error()));
            }
            let library: Vec<u16> = "opengl32.dll\0".encode_utf16().collect();
            let library = GetModuleHandleW(library.as_ptr());
            let gl = glow::Context::from_loader_function(|name| {
                let name = CString::new(name).unwrap();
                let address = wglGetProcAddress(name.as_ptr().cast());
                if matches!(address as isize, -1..=3) {
                    GetProcAddress(library, name.as_ptr().cast())
                } else {
                    address
                }
            });
            Ok((native, gl))
        }
    }

    impl Drop for Native {
        fn drop(&mut self) {
            // SAFETY: every handle is 0 or was made in `new` for this value alone. Each is released once,
            // the context before the window it draws to.
            unsafe {
                if self.rc != 0 {
                    wglMakeCurrent(0, 0);
                    wglDeleteContext(self.rc);
                }
                if self.dc != 0 { ReleaseDC(self.window, self.dc); }
                if self.window != 0 { DestroyWindow(self.window); }
                UnregisterClassW(self.class as usize as *const u16, GetModuleHandleW(ptr::null()));
            }
        }
    }
}
