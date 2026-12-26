//! Opt-in test of the real immediate viewport and real Control Center widgets.
//! No DockApp, settings persistence, device workers, or control dispatch.
use super::*;
use std::sync::{Arc, Mutex};
use winit::platform::windows::EventLoopBuilderExtWindows;

const ROOT_TITLE: &str = "DesktopUI glass renderer test";
const PANEL_TITLE: &str = "DesktopUI glass renderer test panel";

struct Probe {
    started: Instant,
    acrylic: appearance::AcrylicBackdrop,
    transparent: bool,
    samples: Arc<Mutex<Vec<u32>>>,
}

impl eframe::App for Probe {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let elapsed = self.started.elapsed().as_secs_f32();
        if elapsed > 4.0 {
            // First, so nothing below can keep the window on screen.
            self.acrylic.hide();
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
            return;
        }
        let blue = elapsed > 2.0;
        CentralPanel::default()
            .frame(Frame::none().fill(if blue { Color32::BLUE } else { Color32::RED }))
            .show(ctx, |_| {});
        let Some(root) = ctx.input(|i| i.viewport().inner_rect) else {
            ctx.request_repaint();
            return;
        };
        let scale = ctx.pixels_per_point();
        let left = (root.left() * scale).round() as i32 + 40;
        let top = (root.top() * scale).round() as i32 + 40;
        let place = RECT {
            left,
            top,
            right: left + (controls::QUICK_WIDTH * scale).round() as i32,
            bottom: top + (controls::QUICK_HEIGHT * scale).round() as i32,
        };
        let mut commands = vec![];
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of(PANEL_TITLE),
            panel_viewport_builder(PANEL_TITLE, place, scale, true),
            |child, _| {
                CentralPanel::default()
                    .frame(Frame::none())
                    .show(child, |ui| {
                        controls::quick_with_preferences(
                            ui,
                            child.screen_rect(),
                            controls::State {
                                power: &PowerState::default(),
                                audio: &AudioState::default(),
                                net: &NetState::default(),
                                radios: &RadioSnapshot::default(),
                                native_switches: Default::default(),
                                brightness: None,
                                health: None,
                                notice: None,
                                light: false,
                            },
                            &Settings::default(),
                            self.acrylic.active(),
                            false,
                            None,
                            None,
                            &mut commands,
                        );
                    });
            },
        );
        assert!(commands.is_empty());
        if let Some(hwnd) = appearance::owned_viewport(PANEL_TITLE) {
            if !self.transparent {
                self.transparent = appearance::enable_transparency(hwnd);
            }
            appearance::set_hit_regions(hwnd, &[panel_hit_region(Page::Quick, place, scale)]);
            appearance::prepare_topbar_popup(hwnd, place, true);
            self.acrylic.set_tint(controls::QUICK_TINT);
            self.acrylic.set_opacity(controls::QUICK_BLUR);
            self.acrylic.show(
                hwnd,
                place.left,
                place.top,
                place.right - place.left,
                place.bottom - place.top,
                (2.0 * controls::QUICK_RADIUS * scale).round() as i32,
                false,
            );
            let mut samples = self.samples.lock().unwrap();
            if (samples.is_empty() && elapsed > 1.5) || (samples.len() == 1 && elapsed > 3.5) {
                let pixel = appearance::glass_tests::screen_pixel(
                    place.left + (12.0 * scale) as i32,
                    place.top + (200.0 * scale) as i32,
                );
                eprintln!("real Control Center: native={}, composition={}, blue={blue}, pixel={pixel:06x}",
                    self.acrylic.active(), self.acrylic.can_fade());
                samples.push(pixel);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

#[test]
#[ignore = "opens isolated Control Center renderer on an interactive Windows desktop"]
fn actual_control_center_renderer_is_translucent() {
    // An always-on-top test window must never outlive its test, whatever stalls.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(12));
        eprintln!("Renderer test did not close its window in time");
        std::process::exit(101);
    });
    let samples = Arc::new(Mutex::new(Vec::new()));
    let result = samples.clone();
    eframe::run_native(
        ROOT_TITLE,
        eframe::NativeOptions {
            renderer: eframe::Renderer::Glow,
            viewport: ViewportBuilder::default()
                .with_position([100., 100.])
                .with_inner_size([600., 650.])
                .with_transparent(true)
                .with_decorations(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_active(false),
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |_| {
            Ok(Box::new(Probe {
                started: Instant::now(),
                transparent: false,
                acrylic: appearance::AcrylicBackdrop::with_wallpaper(
                    appearance::PANEL_WALLPAPER_SHARE,
                ),
                samples,
            }))
        }),
    )
    .unwrap();
    let samples = result.lock().unwrap();
    assert_eq!(samples.len(), 2);
    let (red, blue) = (samples[0], samples[1]);
    assert!(
        (red & 255) > (blue & 255) + 40,
        "Actual popup hid the red background"
    );
    assert!(
        ((blue >> 16) & 255) > ((red >> 16) & 255) + 40,
        "Actual popup hid the blue background"
    );
}
