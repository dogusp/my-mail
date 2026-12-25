//! Pictures of what a test shows, for whoever looks at a run: only when `MY_MAIL_PICTURES` names a folder. They are written as
//! PPM, which needs no library and which every viewer and converter reads.

use std::collections::HashMap;
use std::io::Read as _;
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;
use zbus::{OwnedFd, OwnedVariant, Variant};

use super::Desk;

/// Something slides or fades until then.
const SETTLED: Duration = Duration::from_millis(700);

impl Desk {
    /// The screen as it is now, in the file `name`. Only for eyes: nothing is compared.
    pub(crate) fn picture(&self, name: &str) {
        let Some(folder) = std::env::var_os("MY_MAIL_PICTURES") else {
            return;
        };
        std::thread::sleep(SETTLED);
        let (width, height, pixels) = if self.is_wayland() {
            self.of_kwin()
        } else {
            self.of_x11()
        };
        let mut file = format!("P6\n{width} {height}\n255\n").into_bytes();
        file.extend(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|[blue, green, red, _]| [*red, *green, *blue]),
        );
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{name}.ppm")), file).unwrap();
    }

    fn of_x11(&self) -> (u32, u32, Vec<u8>) {
        let name = &self.display.as_ref().unwrap().name;
        let (connection, screen) = RustConnection::connect(Some(name)).unwrap();
        let screen = &connection.setup().roots[screen];
        let (width, height) = (screen.width_in_pixels, screen.height_in_pixels);
        let format = xproto::ImageFormat::Z_PIXMAP;
        let image = connection.get_image(format, screen.root, 0, 0, width, height, u32::MAX);
        let pixels = image.unwrap().reply().unwrap().data;
        (width.into(), height.into(), pixels)
    }

    /// `KWin` sends the picture through a pipe, and says how large it is.
    fn of_kwin(&self) -> (u32, u32, Vec<u8>) {
        let (mut from, to) = std::io::pipe().unwrap();
        let read = std::thread::spawn(move || {
            let mut pixels = Vec::new();
            from.read_to_end(&mut pixels).unwrap();
            pixels
        });
        let answer = self.runtime.block_on(async {
            let bus = zbus::connection::Builder::address(self.address.as_str());
            let bus = bus.build().await.unwrap();
            let options: HashMap<&str, Variant<'_>> = HashMap::new();
            let to = OwnedFd::from(std::os::fd::OwnedFd::from(to));
            bus.call_method(
                Some("org.kde.KWin"),
                "/org/kde/KWin/ScreenShot2",
                Some("org.kde.KWin.ScreenShot2"),
                "CaptureWorkspace",
                &(options, to),
            )
            .await
            .unwrap()
        });
        let size: HashMap<String, OwnedVariant> = answer.body().deserialize().unwrap();
        let of = |name: &str| u32::try_from(&size[name]).unwrap();
        let (width, height, stride) = (of("width"), of("height"), of("stride"));
        let pixels = read.join().unwrap();
        let line = usize::try_from(width).unwrap() * 4;
        let lines = pixels.chunks_exact(usize::try_from(stride).unwrap());
        let mut pixels: Vec<u8> = lines.flat_map(|pixels| &pixels[..line]).copied().collect();
        // The numbers of Qt's `QImage::Format`: 32 bits with blue first in memory, or with red first.
        match of("format") {
            4..=6 => {}
            16..=18 => {
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
            }
            other => panic!("KWin sends its picture in the format {other}"),
        }
        (width, height, pixels)
    }
}
