//! 仅在启动时同步枚举屏幕。运行时按 configure 和 release 事件异步提交。
use super::{Layer, Screen, copy_argb};
use anyhow::{Context, Result};
use memmap2::MmapMut;
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use std::collections::HashMap;
use std::io::ErrorKind;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use tiny_skia::Pixmap;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum,
    backend::WaylandError,
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

pub struct Wayland {
    queue: EventQueue<State>,
    state: State,
    compositor: wl_compositor::WlCompositor,
    shell: zwlr_layer_shell_v1::ZwlrLayerShellV1,
    shm: wl_shm::WlShm,
}

struct State {
    manager: zxdg_output_manager_v1::ZxdgOutputManagerV1,
    /// 按注册表的名称区分热插拔前后的设备。
    outputs: HashMap<u32, Output>,
    layers: [Option<Overlay>; 3],
}

struct Output {
    wl: wl_output::WlOutput,
    xdg: zxdg_output_v1::ZxdgOutputV1,
    screen: Screen,
}

impl Wayland {
    /// 绑定 KDE 提供的图层协议和逻辑屏幕几何，初次显示前读取缩放及刷新率。
    pub fn new() -> Result<Self> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init(&conn)?;
        let qh = queue.handle();
        let compositor = globals.bind(&qh, 4..=4, ())?;
        let shell = globals
            .bind(&qh, 1..=4, ())
            .context("Wayland compositor lacks layer-shell")?;
        let shm = globals.bind(&qh, 1..=1, ())?;
        let mut state = State {
            manager: globals
                .bind(&qh, 1..=3, ())
                .context("Wayland compositor lacks xdg-output")?,
            outputs: HashMap::new(),
            layers: Default::default(),
        };
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                state.add_output(globals.registry(), global.name, global.version, &qh);
            }
        }
        queue.roundtrip(&mut state)?;
        Ok(Self {
            queue,
            state,
            compositor,
            shell,
            shm,
        })
    }

    pub fn fd(&self) -> RawFd {
        self.queue.as_fd().as_raw_fd()
    }

    pub fn screen(&self, x: f64, y: f64) -> Option<Screen> {
        self.state
            .outputs
            .values()
            .map(|o| o.screen)
            .find(|s| s.contains(x, y))
    }

    pub fn visible(&self, layer: Layer) -> bool {
        self.state.layers[layer as usize]
            .as_ref()
            .is_some_and(|w| w.committed)
    }

    pub fn hide(&mut self, layer: Layer) {
        self.state.layers[layer as usize] = None;
    }

    /// 读取合成器已就绪的事件，暂时无数据时交还主循环等待。
    pub fn pump(&mut self) -> Result<()> {
        if let Some(reader) = self.queue.prepare_read() {
            match reader.read() {
                Ok(_) => (),
                Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => (),
                Err(e) => return Err(e.into()),
            }
        }
        self.queue.dispatch_pending(&mut self.state)?;
        for layer in self.state.layers.iter_mut().flatten() {
            layer.submit();
        }
        self.queue.flush()?;
        Ok(())
    }

    /// 图层与输出绑定，跨屏或像素大小变化时销毁旧图层再等待新配置。
    pub fn show(
        &mut self,
        layer: Layer,
        screen: Screen,
        x: i32,
        y: i32,
        image: &Pixmap,
    ) -> Result<()> {
        let (&name, output) = self
            .state
            .outputs
            .iter()
            .find(|(_, o)| o.screen == screen)
            .context("Wayland output no longer available")?;
        let slot = &mut self.state.layers[layer as usize];
        let size = (image.width(), image.height());
        if slot
            .as_ref()
            .is_none_or(|w| w.output != name || w.size != size || w.scale != screen.scale)
        {
            // 1. 创建不接收任何输入的表面，忽略面板独占区，确保原点与指针坐标一致。
            let qh = self.queue.handle();
            let surface = self.compositor.create_surface(&qh, ());
            let empty = self.compositor.create_region(&qh, ());
            surface.set_input_region(Some(&empty));
            empty.destroy();
            surface.set_buffer_scale(screen.scale as i32);
            let namespace = match layer {
                Layer::Cat => "catcursor",
                Layer::Laser => "catcursor-laser",
                Layer::Yarn => "catcursor-yarn",
            };
            let role = self.shell.get_layer_surface(
                &surface,
                Some(&output.wl),
                zwlr_layer_shell_v1::Layer::Overlay,
                namespace.into(),
                &qh,
                layer,
            );
            use zwlr_layer_surface_v1::Anchor;
            role.set_anchor(Anchor::Top | Anchor::Left);
            role.set_exclusive_zone(-1);
            role.set_size(size.0 / screen.scale, size.1 / screen.scale);
            role.set_margin(y, 0, 0, x);
            surface.commit();

            // 2. 最多两帧交给合成器，第三帧只保存最新状态，避免输入突发时排队。
            let bytes = image.data().len();
            let total = i32::try_from(bytes * 3)?;
            let file = memfd_create("catcursor", MemfdFlags::CLOEXEC)?;
            ftruncate(&file, total as u64)?;
            // SAFETY: 此 memfd 仅用于本图层，创建后不再截断。仅向未交付或已 release 的槽写入。
            let memory = unsafe { MmapMut::map_mut(&file)? };
            let pool = self.shm.create_pool(file.as_fd(), total, &qh, ());
            let buffers = std::array::from_fn(|i| {
                pool.create_buffer(
                    (i * bytes) as i32,
                    size.0 as i32,
                    size.1 as i32,
                    (size.0 * 4) as i32,
                    wl_shm::Format::Argb8888,
                    &qh,
                    layer,
                )
            });
            pool.destroy();
            *slot = Some(Overlay {
                output: name,
                size,
                scale: screen.scale,
                surface,
                role,
                memory,
                buffers,
                busy: [false; 3],
                pending: None,
                configured: false,
                committed: false,
            });
        }
        // 3. 配置和缓冲回收都可能延后，空闲时仍会由 pump 提交最后一帧。
        let w = slot.as_mut().unwrap();
        let index = w.busy.iter().position(|busy| !busy).unwrap();
        let bytes = image.data().len();
        copy_argb(image, &mut w.memory[index * bytes..(index + 1) * bytes]);
        w.pending = Some((index, x, y));
        w.submit();
        Ok(())
    }
}

struct Overlay {
    output: u32,
    size: (u32, u32),
    scale: u32,
    surface: wl_surface::WlSurface,
    role: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    memory: MmapMut,
    buffers: [wl_buffer::WlBuffer; 3],
    busy: [bool; 3],
    /// 尚未提交的缓冲编号及屏幕局部逻辑坐标。
    pending: Option<(usize, i32, i32)>,
    configured: bool,
    committed: bool,
}

impl Overlay {
    /// 首次配置前不能附加缓冲；始终留出一个槽供后续帧覆盖。
    fn submit(&mut self) {
        if !self.configured || self.busy.iter().filter(|b| **b).count() >= 2 {
            return;
        }
        if let Some((index, x, y)) = self.pending.take() {
            self.role.set_margin(y, 0, 0, x);
            self.surface.attach(Some(&self.buffers[index]), 0, 0);
            self.surface
                .damage_buffer(0, 0, self.size.0 as i32, self.size.1 as i32);
            self.surface.commit();
            self.busy[index] = true;
            self.committed = true;
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.role.destroy();
        self.surface.destroy();
        for buffer in &self.buffers {
            buffer.destroy();
        }
    }
}

impl State {
    /// wl_output 提供缩放与刷新率，逻辑坐标使用 xdg-output 以支持分数缩放。
    fn add_output(
        &mut self,
        registry: &wl_registry::WlRegistry,
        name: u32,
        version: u32,
        qh: &QueueHandle<Self>,
    ) {
        let wl = registry.bind(name, version.min(4), qh, name);
        let xdg = self.manager.get_xdg_output(&wl, qh, name);
        self.outputs.insert(
            name,
            Output {
                wl,
                xdg,
                screen: Screen {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    scale: 1,
                    hz: 60,
                },
            },
        );
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                version,
                interface,
            } if interface == "wl_output" => state.add_output(registry, name, version, qh),
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(o) = state.outputs.remove(&name) {
                    for slot in &mut state.layers {
                        if slot.as_ref().is_some_and(|w| w.output == name) {
                            *slot = None;
                        }
                    }
                    o.xdg.destroy();
                    if wayland_client::Proxy::version(&o.wl) >= 3 {
                        o.wl.release();
                    }
                }
            }
            _ => (),
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(id) else {
            return;
        };
        match event {
            wl_output::Event::Scale { factor } => output.screen.scale = factor.max(1) as u32,
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                refresh,
                ..
            } if flags.contains(wl_output::Mode::Current) && refresh > 0 => {
                output.screen.hz = ((refresh + 500) / 1000).max(1) as u32
            }
            _ => (),
        }
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(id) else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                output.screen.x = x;
                output.screen.y = y;
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                output.screen.width = width.max(0) as u32;
                output.screen.height = height.max(0) as u32;
            }
            _ => (),
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, Layer> for State {
    fn event(
        state: &mut Self,
        role: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        layer: &Layer,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // 跨屏后，旧表面已入队的事件不能影响同名的新图层。
        let slot = &mut state.layers[*layer as usize];
        let Some(w) = slot.as_mut().filter(|w| w.role == *role) else {
            return;
        };
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                role.ack_configure(serial);
                w.configured = true;
            }
            zwlr_layer_surface_v1::Event::Closed => *slot = None,
            _ => (),
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Layer> for State {
    fn event(
        state: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        layer: &Layer,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(w) = &mut state.layers[*layer as usize]
            && let Some(i) = w.buffers.iter().position(|b| b == buffer)
        {
            w.busy[i] = false;
        }
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(State: ignore zxdg_output_manager_v1::ZxdgOutputManagerV1);
