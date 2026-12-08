use crate::{wide_null, WM_APP_ICON_READY, WM_APP_PREVIEW_READY};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_BIGGERSIZEOK,
    SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub path_key: String,
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA8888 pixels ready for Direct2D `CreateBitmap`.
    pub bgra: Vec<u8>,
}

enum Job {
    Icon { path: PathBuf, size: i32 },
    Preview { path: PathBuf, size: i32 },
    Shutdown,
}

pub struct IconLoader {
    queue: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
    completed_icons: Arc<Mutex<Vec<DecodedImage>>>,
    completed_previews: Arc<Mutex<Vec<DecodedImage>>>,
}

impl IconLoader {
    pub fn start(target_hwnd: isize) -> Self {
        let queue = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
        let completed_icons = Arc::new(Mutex::new(Vec::new()));
        let completed_previews = Arc::new(Mutex::new(Vec::new()));

        let q = queue.clone();
        let ci = completed_icons.clone();
        let cp = completed_previews.clone();

        std::thread::Builder::new()
            .name("kori-icon-worker".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                loop {
                    let job = {
                        let (lock, cv) = &*q;
                        let mut guard = lock.lock().unwrap();
                        while guard.is_empty() {
                            guard = cv.wait(guard).unwrap();
                        }
                        guard.pop_front().unwrap()
                    };

                    match job {
                        Job::Shutdown => break,
                        Job::Icon { path, size } => {
                            let is_img = is_image_ext(&path);
                            let flags = if is_img {
                                SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK
                            } else {
                                SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK
                            };
                            if let Some(img) = load_shell_bitmap(&path, size, flags) {
                                if let Ok(mut out) = ci.lock() {
                                    out.push(img);
                                }
                                let _ = PostMessageW(
                                    HWND(target_hwnd as _),
                                    WM_APP_ICON_READY,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                        Job::Preview { path, size } => {
                            if let Some(img) = load_shell_bitmap(
                                &path,
                                size,
                                SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK,
                            ) {
                                if let Ok(mut out) = cp.lock() {
                                    out.push(img);
                                }
                                let _ = PostMessageW(
                                    HWND(target_hwnd as _),
                                    WM_APP_PREVIEW_READY,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                    }
                }
                CoUninitialize();
            })
            .ok();

        Self {
            queue,
            completed_icons,
            completed_previews,
        }
    }

    pub fn request_icons(&self, paths: &[PathBuf], size: i32) {
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            for p in paths {
                q.push_back(Job::Icon {
                    path: p.clone(),
                    size,
                });
            }
            cv.notify_all();
        }
    }

    pub fn request_preview(&self, path: PathBuf, size: i32) {
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.push_front(Job::Preview { path, size });
            cv.notify_all();
        }
    }

    pub fn take_icons(&self) -> Vec<DecodedImage> {
        self.completed_icons
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default()
    }

    pub fn take_previews(&self) -> Vec<DecodedImage> {
        self.completed_previews
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default()
    }
}

impl Drop for IconLoader {
    fn drop(&mut self) {
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.clear();
            q.push_back(Job::Shutdown);
            cv.notify_all();
        }
    }
}

fn is_image_ext(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "ico"
            )
        })
        .unwrap_or(false)
}

fn load_shell_bitmap(path: &std::path::Path, size: i32, flags: SIIGBF) -> Option<DecodedImage> {
    let wide = wide_null(&path.to_string_lossy());
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let hbmp = factory
            .GetImage(SIZE { cx: size, cy: size }, flags)
            .ok()?;
        let decoded = hbitmap_to_premultiplied_bgra(hbmp, path);
        let _ = DeleteObject(hbmp);
        decoded
    }
}

unsafe fn hbitmap_to_premultiplied_bgra(hbmp: HBITMAP, path: &std::path::Path) -> Option<DecodedImage> {
    let mut bmp = windows::Win32::Graphics::Gdi::BITMAP::default();
    let got = windows::Win32::Graphics::Gdi::GetObjectW(
        hbmp,
        std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAP>() as i32,
        Some(&mut bmp as *mut _ as _),
    );
    if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
        return None;
    }

    let width = bmp.bmWidth as u32;
    let height = bmp.bmHeight as u32;
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let hdc = CreateCompatibleDC(None);
    if hdc.0.is_null() {
        return None;
    }
    let lines = GetDIBits(
        hdc,
        hbmp,
        0,
        height,
        Some(pixels.as_mut_ptr() as _),
        &mut bi,
        DIB_RGB_COLORS,
    );
    let _ = DeleteDC(hdc);
    if lines == 0 {
        return None;
    }

    // Some legacy Win32 icons return all-zero alpha even when RGB has content.
    let any_alpha = pixels.chunks_exact(4).any(|px| px[3] != 0);
    if !any_alpha {
        for px in pixels.chunks_exact_mut(4) {
            if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                px[3] = 255;
            }
        }
    } else {
        // Premultiply alpha for Direct2D D2D1_ALPHA_MODE_PREMULTIPLIED
        for px in pixels.chunks_exact_mut(4) {
            let a = px[3] as u16;
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((px[0] as u16 * a + 127) / 255) as u8;
                px[1] = ((px[1] as u16 * a + 127) / 255) as u8;
                px[2] = ((px[2] as u16 * a + 127) / 255) as u8;
            }
        }
    }

    Some(DecodedImage {
        path_key: path.to_string_lossy().to_ascii_lowercase(),
        width,
        height,
        bgra: pixels,
    })
}
