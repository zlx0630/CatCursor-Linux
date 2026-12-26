//! X11 的指针和窗口均使用根窗口像素坐标，输入区域通过 Shape 置空。
use super::{Layer, Screen, copy_argb};
use anyhow::{Context, Result, bail, ensure};
use std::os::fd::{AsRawFd, RawFd};
use tiny_skia::Pixmap;
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        Event,
        randr::{ConnectionExt as _, NotifyMask},
        shape::{ConnectionExt as _, SK, SO},
        xproto::*,
    },
    rust_connection::RustConnection,
};

pub struct X11 {
    conn: RustConnection,
    root: Window,
    visual: Visualid,
    colormap: Colormap,
    gc: Gcontext,
    layers: [Option<Overlay>; 3],
    pub screens: Vec<Screen>,
    pixels: Vec<u8>,
}

struct Overlay {
    window: Window,
    backing: x11rb::protocol::xproto::Pixmap,
    size: (u16, u16),
}

impl X11 {
    /// X11 透明表面要求 32 位视觉，不能退回会遮挡桌面的普通窗口。
    pub fn new() -> Result<Self> {
        let (conn, index) = x11rb::connect(None)?;
        let screen = &conn.setup().roots[index];
        let root = screen.root;
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| &d.visuals)
            .find(|v| {
                v.class == VisualClass::TRUE_COLOR
                    && v.red_mask == 0xff0000
                    && v.green_mask == 0xff00
                    && v.blue_mask == 0xff
            })
            .context("X11 needs an ARGB visual")?
            .visual_id;
        let colormap = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual)?
            .check()?;
        let gc = conn.generate_id()?;
        let sample = conn.generate_id()?;
        conn.create_pixmap(32, sample, root, 1, 1)?;
        conn.create_gc(gc, sample, &CreateGCAux::new())?.check()?;
        conn.free_pixmap(sample)?;
        conn.randr_select_input(root, NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE)?
            .check()?;
        let mut x = Self {
            conn,
            root,
            visual,
            colormap,
            gc,
            layers: Default::default(),
            screens: Vec::new(),
            pixels: Vec::new(),
        };
        x.refresh_screens()?;
        Ok(x)
    }

    /// 按当前显示模式计算刷新率；无活动控制器的虚拟桌面使用根窗口。
    fn refresh_screens(&mut self) -> Result<()> {
        let r = self
            .conn
            .randr_get_screen_resources_current(self.root)?
            .reply()?;
        self.screens.clear();
        for &id in &r.crtcs {
            let info = self
                .conn
                .randr_get_crtc_info(id, r.config_timestamp)?
                .reply()?;
            if info.width == 0 || info.height == 0 {
                continue;
            }
            let hz = r
                .modes
                .iter()
                .find(|m| m.id == info.mode && m.dot_clock > 0 && m.htotal > 0 && m.vtotal > 0)
                .map(|m| (m.dot_clock as f64 / m.htotal as f64 / m.vtotal as f64).round() as u32)
                .filter(|hz| *hz > 0)
                .unwrap_or(60);
            self.screens.push(Screen {
                x: info.x.into(),
                y: info.y.into(),
                width: info.width.into(),
                height: info.height.into(),
                scale: 1,
                hz,
            });
        }
        if self.screens.is_empty() {
            let root = self.conn.get_geometry(self.root)?.reply()?;
            self.screens.push(Screen {
                x: 0,
                y: 0,
                width: root.width.into(),
                height: root.height.into(),
                scale: 1,
                hz: 60,
            });
        }
        Ok(())
    }

    pub fn fd(&self) -> RawFd {
        self.conn.stream().as_raw_fd()
    }

    pub fn pointer(&self) -> Result<(f64, f64)> {
        let p = self.conn.query_pointer(self.root)?.reply()?;
        Ok((p.root_x as f64, p.root_y as f64))
    }

    pub fn pump(&mut self) -> Result<()> {
        let mut changed = false;
        while let Some(event) = self.conn.poll_for_event()? {
            match event {
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => changed = true,
                Event::Error(error) => bail!("X11 protocol error: {error:?}"),
                _ => (),
            }
        }
        if changed {
            self.refresh_screens()?;
        }
        self.conn.flush()?;
        Ok(())
    }

    pub fn visible(&self, layer: Layer) -> bool {
        self.layers[layer as usize].is_some()
    }

    pub fn hide(&mut self, layer: Layer) -> Result<()> {
        if let Some(w) = self.layers[layer as usize].take() {
            self.conn.destroy_window(w.window)?;
            self.conn.free_pixmap(w.backing)?;
        }
        Ok(())
    }

    /// 以服务器端背景图保留最后一帧，避免窗口重新露出时丢失内容。
    pub fn show(&mut self, layer: Layer, x: i32, y: i32, image: &Pixmap) -> Result<()> {
        let size = (
            u16::try_from(image.width())?,
            u16::try_from(image.height())?,
        );
        if self.layers[layer as usize]
            .as_ref()
            .is_some_and(|w| w.size != size)
        {
            self.hide(layer)?;
        }
        // 猫持续刷新时，静止的黑点或毛线球仍应在它上方。
        let front = if layer == Layer::Cat {
            self.layers[Layer::Laser as usize]
                .as_ref()
                .or(self.layers[Layer::Yarn as usize].as_ref())
                .map(|w| w.window)
        } else {
            None
        };
        let slot = &mut self.layers[layer as usize];
        let c = &self.conn;
        // 1. 映射前先确认窗口输入区域为空，防止拦截实际鼠标点击。
        let first = slot.is_none();
        if first {
            let window = c.generate_id()?;
            let backing = c.generate_id()?;
            c.create_pixmap(32, backing, self.root, size.0, size.1)?;
            let attrs = CreateWindowAux::new()
                .background_pixmap(backing)
                .border_pixel(0)
                .override_redirect(1)
                .colormap(self.colormap);
            c.create_window(
                32,
                window,
                self.root,
                x as i16,
                y as i16,
                size.0,
                size.1,
                0,
                WindowClass::INPUT_OUTPUT,
                self.visual,
                &attrs,
            )?;
            c.shape_rectangles(
                SO::SET,
                SK::INPUT,
                ClipOrdering::UNSORTED,
                window,
                0,
                0,
                &[],
            )?
            .check()?;
            *slot = Some(Overlay {
                window,
                backing,
                size,
            });
        }
        // 2. 按服务器的请求长度上限分行上传，再一次性更新可见内容。
        let w = slot.as_ref().unwrap();
        self.pixels.resize(image.data().len(), 0);
        copy_argb(image, &mut self.pixels);
        let stride = size.0 as usize * 4;
        let rows = (c.maximum_request_bytes() - 32) / stride;
        ensure!(rows > 0, "image too wide for X11");
        for (i, chunk) in self.pixels.chunks(rows * stride).enumerate() {
            c.put_image(
                ImageFormat::Z_PIXMAP,
                w.backing,
                self.gc,
                size.0,
                (chunk.len() / stride) as u16,
                0,
                (i * rows) as i16,
                0,
                32,
                chunk,
            )?;
        }
        let position = ConfigureWindowAux::new().x(x).y(y);
        let position = match front {
            Some(id) => position.sibling(id).stack_mode(StackMode::BELOW),
            None => position.stack_mode(StackMode::ABOVE),
        };
        c.configure_window(w.window, &position)?;
        if first {
            c.map_window(w.window)?;
        } else {
            c.clear_area(false, w.window, 0, 0, 0, 0)?;
        }
        Ok(())
    }
}
