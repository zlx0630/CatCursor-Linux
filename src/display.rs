//! 主循环按全局逻辑坐标选屏，各图层的位置相对屏幕左上角。
mod wayland;
mod x11;

use anyhow::{Result, ensure};
use std::{env, os::fd::RawFd};
use tiny_skia::Pixmap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    /// 桌面逻辑坐标，副屏可以在主屏的左侧或上方。
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// 每逻辑像素绘制的缓冲像素数，分数缩放由合成器下采样。
    pub scale: u32,
    /// 当前刷新率，单位 Hz。
    pub hz: u32,
}

impl Screen {
    /// 只有共用一段边界的两块输出才能让猫连续走过去。
    /// @param other 指针将进入的另一块屏幕
    /// @return 是否水平或垂直相邻，排除镜像、对角和未完成枚举的输出
    pub fn adjacent(self, other: Self) -> bool {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width as i32).min(other.x + other.width as i32);
        let bottom = (self.y + self.height as i32).min(other.y + other.height as i32);
        self.width > 0
            && self.height > 0
            && other.width > 0
            && other.height > 0
            && ((left == right && top < bottom) || (top == bottom && left < right))
    }

    /// 用半开区间归属屏幕边界，避免相邻两屏同时命中。
    pub(crate) fn contains(self, x: f64, y: f64) -> bool {
        (0.0..self.width as f64).contains(&(x - self.x as f64))
            && (0.0..self.height as f64).contains(&(y - self.y as f64))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Cat,
    Laser,
    Yarn,
    /// Wayland 上复用另一块输出的猫图层。
    /// 与主图层共用同一帧，各自只显示屏幕内的像素。
    Neighbor,
}

pub enum Display {
    Wayland(Box<wayland::Wayland>),
    X11(Box<x11::X11>),
}

impl Display {
    /// 在 Wayland 会话优先使用原生协议，避免误选同时存在的 XWayland。
    pub fn new() -> Result<Self> {
        if env::var_os("WAYLAND_DISPLAY").is_some() || env::var_os("WAYLAND_SOCKET").is_some() {
            Ok(Self::Wayland(Box::new(wayland::Wayland::new()?)))
        } else {
            Ok(Self::X11(Box::new(x11::X11::new()?)))
        }
    }

    /// 供主循环与输入事件一起等待，连接的所有权仍归显示后端。
    pub fn fd(&self) -> RawFd {
        match self {
            Self::Wayland(w) => w.fd(),
            Self::X11(x) => x.fd(),
        }
    }

    /// 非阻塞处理显示事件并刷新已提交的帧。
    pub fn pump(&mut self) -> Result<()> {
        match self {
            Self::Wayland(w) => w.pump(),
            Self::X11(x) => x.pump(),
        }
    }

    /// Wayland 从 KWin 获取坐标，只有 X11 才直接查询指针。
    pub fn pointer(&self) -> Result<Option<(f64, f64)>> {
        match self {
            Self::Wayland(_) => Ok(None),
            Self::X11(x) => x.pointer().map(Some),
        }
    }

    /// 根据全局指针位置选择屏幕，热插拔期间可能没有匹配项。
    pub fn screen(&self, x: f64, y: f64) -> Option<Screen> {
        match self {
            Self::Wayland(w) => w.screen(x, y),
            Self::X11(display) => display.screens.iter().copied().find(|s| s.contains(x, y)),
        }
    }

    /// 图片为物理像素，窗口原点为屏幕局部逻辑坐标，允许边缘部分超出屏幕。
    pub fn show(
        &mut self,
        layer: Layer,
        screen: Screen,
        x: i32,
        y: i32,
        image: &Pixmap,
    ) -> Result<()> {
        ensure!(
            screen.scale > 0
                && image.width().is_multiple_of(screen.scale)
                && image.height().is_multiple_of(screen.scale),
            "invalid buffer scale"
        );
        match self {
            Self::Wayland(w) => w.show(layer, screen, x, y, image),
            Self::X11(display) => display.show(layer, screen.x + x, screen.y + y, image),
        }
    }

    /// 图层已提交首帧才能参与替代系统光标的判断。
    pub fn visible(&self, layer: Layer) -> bool {
        match self {
            Self::Wayland(w) => w.visible(layer),
            Self::X11(x) => x.visible(layer),
        }
    }

    /// 隐藏时丢弃待提交帧，避免迟到的事件重新映射窗口。
    pub fn hide(&mut self, layer: Layer) -> Result<()> {
        match self {
            Self::Wayland(w) => {
                w.hide(layer);
                Ok(())
            }
            Self::X11(x) => x.hide(layer),
        }
    }
}

/// tiny-skia 已预乘透明度，只需转换成 ARGB8888 的原生字节序。
fn copy_argb(image: &Pixmap, dst: &mut [u8]) {
    copy_pixels(image.data(), dst);
}

/// 将连续的预乘 RGBA 像素换为本机 ARGB8888 字节序。
/// @param src 一行可见像素或整张画布
/// @param dst 当前未提交的共享内存区域或 X11 像素缓冲
fn copy_pixels(src: &[u8], dst: &mut [u8]) {
    for (rgba, pixel) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        pixel.copy_from_slice(
            &u32::from_be_bytes([rgba[3], rgba[0], rgba[1], rgba[2]]).to_ne_bytes(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_edges_are_half_open() {
        let left = Screen {
            x: -1280,
            y: -60,
            width: 1280,
            height: 720,
            scale: 2,
            hz: 60,
        };
        assert!(left.contains(-1280., -60.));
        assert!(left.contains(-0.25, 659.75));
        assert!(!left.contains(0., 0.));
        assert!(!left.contains(-2., 660.));
    }

    #[test]
    fn argb_keeps_premultiplied_colors() {
        let mut image = Pixmap::new(1, 1).unwrap();
        image.data_mut().copy_from_slice(&[127, 1, 15, 128]);
        let mut bytes = [0; 4];
        copy_argb(&image, &mut bytes);
        assert_eq!(u32::from_ne_bytes(bytes), 0x807f010f);
    }
}
