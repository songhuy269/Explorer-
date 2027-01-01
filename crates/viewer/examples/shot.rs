//! Draws files to PNGs: `shot <out folder> <files>...`; for trying the readers by hand.
#![expect(clippy::print_stdout, reason = "a command-line tool")]

use std::time::Instant;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let out = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    for file in args {
        let file = std::path::PathBuf::from(file);
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let began = Instant::now();
        let scene = match arke_viewer::read(&file) {
            Ok(scene) => scene,
            Err(e) => {
                println!("{name}: {e} ({:?})", began.elapsed());
                continue;
            }
        };
        let took = began.elapsed();
        let mut bytes = Vec::new();
        let _ = scene.write(&mut bytes);
        let back = arke_viewer::Scene::read(&mut &bytes[..]);
        assert!(
            back.is_ok_and(|b| b == scene),
            "{name}: not the same after the pipe"
        );
        println!(
            "{name}: {} tris {} paths {} points flat={} cut={} {:?} read in {took:?}",
            scene.tris.len(),
            scene.paths.len(),
            scene.points.len(),
            scene.flat,
            scene.cut,
            scene.facts
        );
        let painter = arke_viewer::Painter::new(scene);
        let camera = arke_viewer::Camera::fit(painter.scene(), 1.4, false);
        let ground = if painter.scene().flat {
            [[33, 40, 48]; 2]
        } else {
            [[236, 240, 245], [196, 204, 214]]
        };
        for quick in [true, false] {
            let began = Instant::now();
            let frame = painter.draw(&camera, 980, 700, arke_viewer::Look { ground, quick });
            println!("   quick={quick} drawn in {:?}", began.elapsed());
            if !quick {
                let png = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba);
                let _ = png.map(|p| p.save(out.join(format!("{name}.png"))));
            }
        }
    }
}
