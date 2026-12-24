//! Layered render windows and surfaces. They can all be discarded without
//! affecting the command window, tray icon, or registered hotkeys.
use crate::{
    display::Bounds,
    game::{Kind, Position},
    icons::blend,
    map_ui::View,
    platform::wide,
    radar::Frame,
};
#[cfg(test)]
use crate::{game::Point, icons::IconSheet, settings::Settings};
use std::{io, mem, ptr};
use windows_sys::Win32::{
    Foundation::{
        ERROR_CLASS_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE,
        WPARAM,
    },
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

mod capture;
mod radar_surface;
#[cfg(test)]
mod tests;
pub(crate) use capture::Capture;
#[cfg(feature = "diagnostics")]
pub use capture::ReportWindow;
#[cfg(test)]
pub(crate) use tests::reward_rows;
const TRANSPARENT_PIXEL: u32 = rgb(1, 0, 1);
const CONTOUR_CORE: u32 = rgb(147, 169, 184);

mod atlas_surface;
mod contour_layer;

const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    red as u32 | (green as u32) << 8 | (blue as u32) << 16
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RadarOutput {
    Visible,
    Clipped,
}

// UpdateLayeredWindow copies the entire bitmap, including transparent pixels.
// Use the same intersection to decide visibility for both rendering paths.
fn radar_destination(bounds: Bounds, frame: &Frame<'_>) -> Option<Bounds> {
    let settings = frame.settings;
    if frame.view.large
        && (!settings.poi_in_clip || (settings.contour && !settings.contour_in_clip))
    {
        return Some(bounds);
    }
    let [l, t, r, b] = frame.view.clip;
    let (left, top) = (l.max(0), t.max(0));
    let (right, bottom) = (r.min(bounds.width), b.min(bounds.height));
    (left < right && top < bottom).then(|| Bounds {
        x: bounds.x + left,
        y: bounds.y + top,
        width: right - left,
        height: bottom - top,
    })
}

pub struct Overlay {
    window: HWND,
    surface: Option<Surface>,
    contour_layer: Option<contour_layer::ContourLayer>,
    split_enabled: bool,
    #[cfg(feature = "diagnostics")]
    dynamic_bounds: Option<(Bounds, [i32; 2])>,
}

impl Overlay {
    pub fn new() -> Self {
        Self {
            window: ptr::null_mut(),
            surface: None,
            contour_layer: None,
            split_enabled: std::env::var_os("TSOE_LEGACY_RADAR").is_none(),
            #[cfg(feature = "diagnostics")]
            dynamic_bounds: None,
        }
    }

    fn ensure_window(&mut self) -> io::Result<()> {
        if self.window.is_null() {
            self.window = create_layer("TrueSight Of Exile")?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn test_handle(&self) -> HWND {
        self.window
    }

    pub fn lost(&self) -> bool {
        (!self.window.is_null() && unsafe { IsWindow(self.window) == 0 })
            || self
                .contour_layer
                .as_ref()
                .is_some_and(|layer| layer.lost())
    }

    pub fn hide(&self) {
        self.hide_contour();
        if !self.window.is_null() {
            unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }

    pub fn discard_surfaces(&mut self) {
        self.hide();
        self.surface = None;
        self.contour_layer = None;
        if !self.window.is_null() {
            unsafe { DestroyWindow(self.window) };
            self.window = ptr::null_mut();
        }
        #[cfg(feature = "diagnostics")]
        {
            self.dynamic_bounds = None;
        }
    }

    fn hide_contour(&self) {
        if let Some(layer) = &self.contour_layer {
            layer.hide();
        }
    }

    pub fn draw(
        &mut self,
        bounds: Bounds,
        frame: Frame<'_>,
        contour: &std::sync::Arc<[[Position; 2]]>,
    ) -> io::Result<RadarOutput> {
        let Some(destination) = radar_destination(bounds, &frame) else {
            self.hide();
            return Ok(RadarOutput::Clipped);
        };
        self.ensure_window()?;
        if self.split_enabled && frame.view.large && frame.settings.contour && !contour.is_empty() {
            match self.draw_split(bounds, &frame, contour) {
                Ok(()) => return Ok(RadarOutput::Visible),
                Err(_) => {
                    self.contour_layer = None;
                    self.split_enabled = false;
                }
            }
        }
        self.hide_contour();
        let origin = [destination.x - bounds.x, destination.y - bounds.y];
        self.present(destination, false, frame.view.large, |surface| {
            surface.draw(frame, origin, false);
            Ok(())
        })?;
        Ok(RadarOutput::Visible)
    }

    pub fn draw_marks(&mut self, bounds: Bounds, frame: &crate::display::Frame) -> io::Result<()> {
        self.ensure_window()?;
        self.hide_contour();
        self.present(bounds, true, false, |surface| surface.draw_atlas(frame))
    }

    fn present(
        &mut self,
        bounds: Bounds,
        _atlas: bool,
        partial_updates: bool,
        draw: impl FnOnce(&mut Surface) -> io::Result<()>,
    ) -> io::Result<()> {
        #[cfg(feature = "diagnostics")]
        {
            self.dynamic_bounds = None;
        }
        if self
            .surface
            .as_ref()
            .is_none_or(|surface| surface.size != (bounds.width, bounds.height))
        {
            self.surface = Some(Surface::new(bounds.width, bounds.height)?);
        }
        let surface = self.surface.as_mut().unwrap();
        draw(surface)?;
        let content = partial_updates.then(|| surface.content_rect());
        let position = POINT {
            x: bounds.x,
            y: bounds.y,
        };
        let size = SIZE {
            cx: bounds.width,
            cy: bounds.height,
        };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        #[cfg(feature = "diagnostics")]
        let _perf = _atlas.then(|| crate::atlas_revealer::perf::scope("present"));
        unsafe {
            let visible = IsWindowVisible(self.window) != 0;
            // Include the previous content so moving shapes leave no stale pixels.
            let partial = visible
                && surface
                    .presented_content
                    .zip(content)
                    .is_some_and(|(previous, current)| {
                        let dirty = union_rect(previous, current);
                        UpdateLayeredWindowIndirect(
                            self.window,
                            &UPDATELAYEREDWINDOWINFO {
                                cbSize: mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                                hdcDst: ptr::null_mut(),
                                pptDst: &position,
                                psize: &size,
                                hdcSrc: surface.dc,
                                pptSrc: &origin,
                                crKey: 0,
                                pblend: &blend,
                                dwFlags: ULW_ALPHA | ULW_EX_NORESIZE,
                                prcDirty: &dirty,
                            },
                        ) != 0
                    });
            if !partial
                && UpdateLayeredWindow(
                    self.window,
                    ptr::null_mut(),
                    &position,
                    &size,
                    surface.dc,
                    &origin,
                    0,
                    &blend,
                    ULW_ALPHA,
                ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            surface.presented_content = content;
            if !visible {
                ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
        }
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.discard_surfaces();
    }
}

unsafe extern "system" fn layer_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => unsafe { DefWindowProcW(window, msg, w, l) },
    }
}

fn create_layer(label: &str) -> io::Result<HWND> {
    let class_name = wide("TrueSight Of Exile Overlay");
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(layer_proc),
            hInstance: instance,
            lpszClassName: class_name.as_ptr(),
            ..mem::zeroed()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(io::Error::last_os_error());
        }
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name.as_ptr(),
            wide(label).as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(window)
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    size: (i32, i32),
    pixels: *mut u8,
    font_resource: HANDLE,
    font: HFONT,
    atlas_text: std::cell::RefCell<atlas_surface::AtlasText>,
    segments: Vec<POINT>,
    lengths: Vec<u32>,
    presented_content: Option<RECT>,
}

impl Surface {
    #[cfg(any(test, feature = "diagnostics"))]
    fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        if !(0..self.size.0).contains(&x) || !(0..self.size.1).contains(&y) {
            return [0; 4];
        }
        let index = y as usize * self.size.0 as usize + x as usize;
        unsafe { *self.pixels.cast::<[u8; 4]>().add(index) }
    }

    fn content_rect(&self) -> RECT {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let pixels = unsafe { std::slice::from_raw_parts(self.pixels, width * height * 4) };
        content_rect(pixels, width, height, false)
    }

    fn new(width: i32, height: i32) -> io::Result<Self> {
        unsafe {
            let screen = GetDC(ptr::null_mut());
            if screen.is_null() {
                return Err(io::Error::last_os_error());
            }
            let dc = CreateCompatibleDC(screen);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..mem::zeroed()
                },
                ..mem::zeroed()
            };
            let mut pixels = ptr::null_mut();
            let bitmap = CreateDIBSection(
                screen,
                &info,
                DIB_RGB_COLORS,
                &mut pixels,
                ptr::null_mut(),
                0,
            );
            ReleaseDC(ptr::null_mut(), screen);
            if dc.is_null() || bitmap.is_null() || pixels.is_null() {
                let error = io::Error::last_os_error();
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                if !dc.is_null() {
                    DeleteDC(dc);
                }
                return Err(error);
            }
            let old_bitmap = SelectObject(dc, bitmap);
            let mut font_count = 0;
            let font_resource = AddFontMemResourceEx(
                crate::GEOLOGICA.as_ptr().cast_mut().cast(),
                crate::GEOLOGICA.len() as u32,
                ptr::null(),
                &raw mut font_count,
            );
            let font = CreateFontW(
                -13,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                wide("Geologica").as_ptr(),
            );
            Ok(Self {
                dc,
                bitmap,
                old_bitmap,
                size: (width, height),
                pixels: pixels.cast(),
                font_resource,
                font,
                atlas_text: Default::default(),
                segments: Vec::new(),
                lengths: Vec::new(),
                presented_content: None,
            })
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_bitmap);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
            DeleteObject(self.font);
            if !self.font_resource.is_null() {
                RemoveFontMemResourceEx(self.font_resource);
            }
        }
    }
}

fn project_position(view: View, player: Position, point: Position) -> [f32; 2] {
    let dx = point.x - player.x;
    let dy = point.y - player.y;
    let dz = (point.z - player.z) / crate::offsets::GRID_TO_WORLD;
    [
        view.center[0] + view.scale * (dx - dy) * 0.78043,
        view.center[1] + view.scale * (dz - dx - dy) * 0.62524,
    ]
}

fn pixel_point([x, y]: [f32; 2]) -> POINT {
    POINT {
        x: x.round() as i32,
        y: y.round() as i32,
    }
}

fn normalize_gdi_alpha(pixels: &mut [u8]) {
    const fn dib_color(color: u32) -> u32 {
        (color.swap_bytes() >> 8) & 0x00ff_ffff
    }
    const CORE: u32 = dib_color(CONTOUR_CORE);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let color = u32::from_le_bytes(*pixel) & 0x00ff_ffff;
        *pixel = match color {
            TRANSPARENT_PIXEL => 0,
            CORE => u32::from_le_bytes([126, 116, 100, 174]),
            _ => color | 0xff00_0000,
        }
        .to_le_bytes();
    }
}

fn union_rect(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

fn content_rect(pixels: &[u8], width: usize, height: usize, gdi: bool) -> RECT {
    const BLOCK: usize = 128;
    let nonempty = |bytes: &[u8]| {
        bytes
            .as_chunks::<16>()
            .0
            .iter()
            .any(|block| *block != [0; 16])
    };
    let (mut left, mut top) = (width, height);
    let (mut right, mut bottom) = (0, 0);
    for (y, row) in pixels.chunks_exact(width * 4).enumerate() {
        let blocks = row.chunks(BLOCK * 4);
        let contains_content =
            |block: &[u8]| {
                if gdi {
                    const RGB: u128 = 0x00ff_ffff_00ff_ffff_00ff_ffff_00ff_ffff;
                    const CLEAR: u128 = 0x0001_0001_0001_0001_0001_0001_0001_0001;
                    let (words, tail) = block.as_chunks::<16>();
                    words
                        .iter()
                        .any(|word| u128::from_le_bytes(*word) & RGB != CLEAR)
                        || tail.as_chunks::<4>().0.iter().any(|word| {
                            u32::from_le_bytes(*word) & 0x00ff_ffff != TRANSPARENT_PIXEL
                        })
                } else {
                    nonempty(block) || block[block.len() / 16 * 16..].iter().any(|&byte| byte != 0)
                }
            };
        if let Some(first) = blocks.clone().position(contains_content) {
            let trailing = blocks.rev().position(contains_content).unwrap();
            left = left.min(first * BLOCK);
            right = right.max((width.div_ceil(BLOCK) - trailing) * BLOCK);
            top = top.min(y);
            bottom = y + 1;
        }
    }
    if bottom == 0 {
        return RECT {
            left: 0,
            top: 0,
            right: i32::from(!gdi),
            bottom: i32::from(!gdi),
        };
    }
    RECT {
        left: left as i32,
        top: (top / BLOCK * BLOCK) as i32,
        right: right.min(width) as i32,
        bottom: (bottom.div_ceil(BLOCK) * BLOCK).min(height) as i32,
    }
}

#[cfg(test)]
pub(crate) fn check_reward_labels(bounds: Bounds, frame: &crate::display::Frame) {
    let surface = Surface::new(bounds.width, bounds.height).unwrap();
    surface.draw_atlas(frame).unwrap();
    for mark in &frame.marks {
        let crate::display::Mark::Label { at, .. } = mark else {
            panic!()
        };
        assert!(surface.pixel(at[0], at[1])[3] > 0);
    }
}
