// В release не открываем консольное окно на Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod editor;
mod fx;
mod icons;
mod ijtheme;
mod sysinfo;
mod textraster;
mod theme;
mod tree;

fn main() -> eframe::Result<()> {
    // Режим "диалог выбора": запускается IDE как отдельный короткий процесс,
    // печатает выбранный путь и завершается (см. FerriteApp::spawn_picker_mode).
    let args: Vec<String> = std::env::args().collect();
    if let Some(mode) = args.get(1).filter(|a| a.starts_with("--pick-")) {
        let mut d = rfd::FileDialog::new();
        if let Some(dir) = args.get(2) {
            d = d.set_directory(dir);
        }
        let picked = if mode == "--pick-folder" {
            d.set_title("Открыть папку проекта").pick_folder()
        } else {
            d.set_title("Открыть файл").add_filter("Java", &["java"]).add_filter("Все файлы", &["*"]).pick_file()
        };
        if let Some(p) = picked {
            use std::io::Write;
            let _ = writeln!(std::io::stdout(), "{}", p.display());
        }
        return Ok(());
    }
    let arg = args.get(1).map(std::path::PathBuf::from);
    let mut viewport = eframe::egui::ViewportBuilder::default();
    // Для автотестов/скриншотов: начальная позиция окна "x,y" (например, за пределами экрана).
    if let Some((x, y)) = std::env::var("FERRITE_WINDOW_POS").ok().and_then(|v| {
        let (x, y) = v.split_once(',')?;
        Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))
    }) {
        // Тестовое окно не забирает фокус и не появляется на панели задач —
        // не сворачивает полноэкранную игру или другое приложение пользователя.
        viewport = viewport.with_position([x, y]).with_active(false).with_taskbar(false);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title("Ferrite IDE")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([720.0, 420.0])
            // Страховка от "убегающего" ресайза окна без рамки.
            .with_max_inner_size([7680.0, 4320.0])
            // Заголовок окна объединён с главным тулбаром, как в IntelliJ New UI.
            .with_decorations(false),
        renderer: eframe::Renderer::Glow,
        vsync: true,
        // Без MSAA и depth/stencil буферов — экономим видеопамять.
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };
    eframe::run_native(
        "Ferrite IDE",
        options,
        Box::new(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(app::FerriteApp::new(cc, arg)))
        }),
    )
}
