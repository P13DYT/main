use crate::ops::{self, DecodeOptions, EncodeOptions, Level};
use eframe::egui::{self, Color32, RichText};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const MAX_LOG_LINES: usize = 5000;
const GREEN: Color32 = Color32::from_rgb(80, 190, 110);
const YELLOW: Color32 = Color32::from_rgb(220, 180, 60);
const RED: Color32 = Color32::from_rgb(235, 90, 90);

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Decode,
    Encode,
    List,
    Help,
}

impl Tab {
    const ALL: [(Tab, &str); 4] = [
        (Tab::Decode, "Decodificar"),
        (Tab::Encode, "Codificar"),
        (Tab::List, "Listar"),
        (Tab::Help, "Instrucciones"),
    ];
}

/// Messages sent from the worker thread to the UI.
enum Msg {
    Line(Level, String),
    Done(Result<Duration, String>),
}

/// Kinds of native file dialog a path field can open.
#[derive(Clone, Copy)]
enum Pick {
    ArchiveFile,
    AnyFile,
    Folder,
    SaveArchive,
}

impl Pick {
    fn label(self) -> &'static str {
        match self {
            Pick::ArchiveFile | Pick::AnyFile => "Archivo...",
            Pick::Folder => "Carpeta...",
            Pick::SaveArchive => "Guardar como...",
        }
    }

    fn run(self) -> Option<PathBuf> {
        match self {
            Pick::ArchiveFile => rfd::FileDialog::new()
                .add_filter("Bedrock Archive", &["brarchive"])
                .pick_file(),
            Pick::AnyFile => rfd::FileDialog::new().pick_file(),
            Pick::Folder => rfd::FileDialog::new().pick_folder(),
            Pick::SaveArchive => rfd::FileDialog::new()
                .add_filter("Bedrock Archive", &["brarchive"])
                .set_file_name("output.brarchive")
                .save_file(),
        }
    }
}

#[derive(Default)]
pub struct BrArchiveApp {
    tab: Tab,

    dec_path: String,
    dec_out: String,
    dec_recursive: bool,
    dec_pretty: bool,
    dec_overwrite: bool,
    dec_delete: bool,

    enc_path: String,
    enc_out: String,
    enc_recursive: bool,
    enc_dedup: bool,
    enc_skip_root: bool,
    enc_delete: bool,

    list_path: String,
    list_recursive: bool,

    log: Vec<(Level, String)>,
    rx: Option<Receiver<Msg>>,
}

/// Turn the text of a path field into a `PathBuf`, ignoring surrounding
/// whitespace and the quotes Windows adds with "Copy as path".
fn clean_path(text: &str) -> PathBuf {
    PathBuf::from(text.trim().trim_matches('"'))
}

fn path_row(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str, picks: &[Pick]) {
    ui.label(label);
    ui.horizontal(|ui| {
        let buttons_width = 115.0 * picks.len() as f32;
        let width = (ui.available_width() - buttons_width).max(120.0);
        ui.add(
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(width),
        );
        for pick in picks {
            if ui.button(pick.label()).clicked() {
                if let Some(path) = pick.run() {
                    *value = path.display().to_string();
                }
            }
        }
    });
    ui.add_space(6.0);
}

impl BrArchiveApp {
    fn busy(&self) -> bool {
        self.rx.is_some()
    }

    fn push_log(&mut self, level: Level, text: String) {
        self.log.push((level, text));
        if self.log.len() > MAX_LOG_LINES {
            let excess = self.log.len() - MAX_LOG_LINES;
            self.log.drain(..excess);
        }
    }

    /// Run `job` on a worker thread, streaming its log lines to the UI.
    fn spawn<F>(&mut self, ctx: &egui::Context, job: F)
    where
        F: FnOnce(&mut dyn FnMut(Level, String)) -> Result<(), String> + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<Msg>();
        self.rx = Some(rx);
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let start = Instant::now();
            let tx_log = tx.clone();
            let ctx_log = ctx.clone();
            let mut log = move |level: Level, text: String| {
                let _ = tx_log.send(Msg::Line(level, text));
                ctx_log.request_repaint();
            };
            let result = job(&mut log);
            let _ = tx.send(Msg::Done(result.map(|_| start.elapsed())));
            ctx.request_repaint();
        });
    }

    fn poll_worker(&mut self) {
        let mut incoming = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(msg) => {
                        let is_done = matches!(msg, Msg::Done(_));
                        incoming.push(msg);
                        if is_done {
                            break;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }

        let mut finished = false;
        for msg in incoming {
            match msg {
                Msg::Line(level, text) => self.push_log(level, text),
                Msg::Done(Ok(elapsed)) => {
                    finished = true;
                    self.push_log(Level::Ok, format!("Listo en {elapsed:.2?}."));
                }
                Msg::Done(Err(err)) => {
                    finished = true;
                    self.push_log(Level::Error, format!("Error: {err}"));
                }
            }
        }

        if finished {
            self.rx = None;
        } else if disconnected {
            self.rx = None;
            self.push_log(
                Level::Error,
                "La operación terminó de forma inesperada.".to_string(),
            );
        }
    }

    /// Files dropped on the window fill the input of the current tab.
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        let Some(path) = dropped.into_iter().next() else {
            return;
        };
        let text = path.display().to_string();
        match self.tab {
            Tab::Decode => {
                self.dec_recursive = path.is_dir();
                self.dec_path = text;
            }
            Tab::Encode => self.enc_path = text,
            Tab::List => {
                self.list_recursive = path.is_dir();
                self.list_path = text;
            }
            Tab::Help => {}
        }
    }

    // ----- starting jobs ---------------------------------------------------

    fn start_decode(&mut self, ctx: &egui::Context) {
        let path = clean_path(&self.dec_path);
        if path.as_os_str().is_empty() {
            self.push_log(
                Level::Error,
                "Selecciona un archivo .brarchive o la carpeta de un paquete.".to_string(),
            );
            return;
        }
        let recursive = self.dec_recursive || path.is_dir();
        let out = if self.dec_out.trim().is_empty() {
            ops::default_decode_out(&path, recursive)
        } else {
            clean_path(&self.dec_out)
        };
        let opts = DecodeOptions {
            recursive,
            pretty: self.dec_pretty,
            overwrite: self.dec_overwrite,
            delete_source: self.dec_delete,
        };
        self.push_log(
            Level::Info,
            format!("Decodificando \"{}\" -> \"{}\"", path.display(), out.display()),
        );
        self.spawn(ctx, move |log| ops::run_decode(&path, &out, opts, log));
    }

    fn start_encode(&mut self, ctx: &egui::Context) {
        let path = clean_path(&self.enc_path);
        if path.as_os_str().is_empty() {
            self.push_log(
                Level::Error,
                "Selecciona la carpeta (o archivo) que quieres codificar.".to_string(),
            );
            return;
        }
        let recursive = self.enc_recursive;
        let out = if self.enc_out.trim().is_empty() {
            ops::default_encode_out(&path, recursive)
        } else {
            clean_path(&self.enc_out)
        };
        let opts = EncodeOptions {
            recursive,
            dedup: self.enc_dedup,
            skip_root: self.enc_skip_root && recursive,
            delete_source: self.enc_delete,
        };
        self.push_log(
            Level::Info,
            format!("Codificando \"{}\" -> \"{}\"", path.display(), out.display()),
        );
        self.spawn(ctx, move |log| ops::run_encode(&path, &out, opts, log));
    }

    fn start_list(&mut self, ctx: &egui::Context) {
        let path = clean_path(&self.list_path);
        if path.as_os_str().is_empty() {
            self.push_log(
                Level::Error,
                "Selecciona un archivo .brarchive o la carpeta de un paquete.".to_string(),
            );
            return;
        }
        let recursive = self.list_recursive || path.is_dir();
        self.push_log(Level::Info, format!("Listando \"{}\"", path.display()));
        self.spawn(ctx, move |log| ops::run_list(&path, recursive, log));
    }

    // ----- tabs ------------------------------------------------------------

    fn ui_decode(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("Decodificar (extraer)");
        ui.label("Extrae un archivo .brarchive a una carpeta, o todos los .brarchive de un paquete.");
        ui.label("Tip: arrastra el archivo o la carpeta a esta ventana.");
        ui.add_space(10.0);

        let in_hint = if self.dec_recursive {
            "Carpeta del paquete (la que contiene __brarchive/)"
        } else {
            "Archivo .brarchive"
        };
        path_row(
            ui,
            "Entrada",
            &mut self.dec_path,
            in_hint,
            &[Pick::ArchiveFile, Pick::Folder],
        );

        let trimmed = self.dec_path.trim().trim_matches('"').to_string();
        let out_hint = if trimmed.is_empty() {
            "Por defecto: junto a la entrada".to_string()
        } else {
            let recursive = self.dec_recursive || Path::new(&trimmed).is_dir();
            format!(
                "Por defecto: {}",
                ops::default_decode_out(Path::new(&trimmed), recursive).display()
            )
        };
        path_row(
            ui,
            "Carpeta de salida (opcional)",
            &mut self.dec_out,
            &out_hint,
            &[Pick::Folder],
        );

        ui.checkbox(
            &mut self.dec_recursive,
            "Modo paquete (--recursive): decodifica todos los .brarchive de __brarchive/",
        );
        ui.checkbox(
            &mut self.dec_pretty,
            "JSON legible (--pretty): indentado de 2 espacios; los binarios no se tocan",
        );
        ui.checkbox(
            &mut self.dec_overwrite,
            "Sobrescribir archivos existentes (--overwrite)",
        );
        ui.checkbox(
            &mut self.dec_delete,
            "Borrar el .brarchive original al terminar (--delete-source)",
        );

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let button = egui::Button::new(RichText::new("Decodificar").strong());
            if ui.add_enabled(!self.busy(), button).clicked() {
                self.start_decode(ctx);
            }
            if self.busy() {
                ui.spinner();
                ui.label("Trabajando...");
            }
        });
    }

    fn ui_encode(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("Codificar (empaquetar)");
        ui.label("Empaqueta una carpeta en un .brarchive, o todo un paquete en __brarchive/.");
        ui.label("Tip: arrastra la carpeta a esta ventana.");
        ui.add_space(10.0);

        let in_hint = if self.enc_recursive {
            "Carpeta raíz del paquete (resource/behavior pack)"
        } else {
            "Carpeta (o archivo) a empaquetar en un solo .brarchive"
        };
        path_row(
            ui,
            "Entrada",
            &mut self.enc_path,
            in_hint,
            &[Pick::Folder, Pick::AnyFile],
        );

        let trimmed = self.enc_path.trim().trim_matches('"').to_string();
        let out_hint = if trimmed.is_empty() {
            "Por defecto: junto a la entrada".to_string()
        } else {
            format!(
                "Por defecto: {}",
                ops::default_encode_out(Path::new(&trimmed), self.enc_recursive).display()
            )
        };
        let out_label = if self.enc_recursive {
            "Carpeta base de salida (se crea __brarchive/ dentro) (opcional)"
        } else {
            "Archivo .brarchive de salida (opcional)"
        };
        let out_picks: &[Pick] = if self.enc_recursive {
            &[Pick::Folder]
        } else {
            &[Pick::SaveArchive]
        };
        path_row(ui, out_label, &mut self.enc_out, &out_hint, out_picks);

        ui.checkbox(
            &mut self.enc_recursive,
            "Modo paquete (--recursive): un .brarchive por cada carpeta, dentro de __brarchive/",
        );
        let recursive = self.enc_recursive;
        ui.add_enabled(
            recursive,
            egui::Checkbox::new(
                &mut self.enc_skip_root,
                "Dejar sueltos los archivos de la raíz (--skip-root), como un pack de Mojang",
            ),
        );
        ui.checkbox(
            &mut self.enc_dedup,
            "Quitar duplicados (--dedup): guarda una sola vez el contenido idéntico",
        );
        ui.checkbox(
            &mut self.enc_delete,
            "Borrar los originales al terminar (--delete-source)",
        );

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let button = egui::Button::new(RichText::new("Codificar").strong());
            if ui.add_enabled(!self.busy(), button).clicked() {
                self.start_encode(ctx);
            }
            if self.busy() {
                ui.spinner();
                ui.label("Trabajando...");
            }
        });
    }

    fn ui_list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("Listar contenido");
        ui.label("Muestra los nombres de las entradas de un .brarchive sin extraer nada.");
        ui.label("Tip: arrastra el archivo o la carpeta a esta ventana.");
        ui.add_space(10.0);

        let in_hint = if self.list_recursive {
            "Carpeta del paquete (la que contiene __brarchive/)"
        } else {
            "Archivo .brarchive"
        };
        path_row(
            ui,
            "Entrada",
            &mut self.list_path,
            in_hint,
            &[Pick::ArchiveFile, Pick::Folder],
        );

        ui.checkbox(
            &mut self.list_recursive,
            "Modo paquete (--recursive): lista todos los .brarchive de __brarchive/",
        );

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let button = egui::Button::new(RichText::new("Listar").strong());
            if ui.add_enabled(!self.busy(), button).clicked() {
                self.start_list(ctx);
            }
            if self.busy() {
                ui.spinner();
                ui.label("Trabajando...");
            }
        });
    }

    fn ui_help(&self, ui: &mut egui::Ui) {
        ui.heading("Instrucciones");
        ui.add_space(6.0);

        ui.strong("¿Qué es un .brarchive?");
        ui.label(
            "Es el formato (sin compresión) que usa Mojang para juntar muchos archivos pequeños \
             (casi siempre JSON) de los resource y behavior packs de Minecraft Bedrock en un \
             solo archivo. Esta aplicación te deja extraerlos, crearlos y ver su contenido.",
        );
        ui.add_space(10.0);

        ui.strong("Decodificar (extraer)");
        ui.label("1. Elige un archivo .brarchive (o arrástralo a la ventana).");
        ui.label("2. Opcional: elige la carpeta de salida. Si la dejas vacía se crea junto al archivo.");
        ui.label("3. Pulsa \"Decodificar\".");
        ui.label(
            "Si ya existe algún archivo de destino, la operación se detiene sin escribir nada, \
             a menos que actives \"Sobrescribir\". Las entradas que no son JSON (por ejemplo los \
             binarios MCB) siempre se escriben tal cual.",
        );
        ui.add_space(10.0);

        ui.strong("Decodificar un paquete completo (modo paquete)");
        ui.label(
            "Elige la carpeta del pack (la que contiene __brarchive/) y activa \"Modo paquete\". \
             Cada __brarchive/carpeta.brarchive se extrae en <pack>/carpeta/, y \
             __brarchive/__root__.brarchive se extrae en la raíz del pack. Las carpetas \
             existentes se fusionan, nunca se vacían.",
        );
        ui.add_space(10.0);

        ui.strong("Codificar (empaquetar)");
        ui.label("1. Elige la carpeta que quieres empaquetar (solo se usan sus archivos directos).");
        ui.label("2. Opcional: elige dónde guardar el .brarchive. Si no existe, se crea.");
        ui.label("3. Pulsa \"Codificar\". Si el archivo de salida ya existe, no se sobrescribe.");
        ui.label("Los nombres de archivo no pueden superar los 247 bytes (limitación del formato).");
        ui.add_space(10.0);

        ui.strong("Codificar un paquete completo (modo paquete)");
        ui.label(
            "Activa \"Modo paquete\" y elige la raíz del pack. Se crea un .brarchive por cada \
             carpeta dentro de <pack>/__brarchive/, reflejando la estructura. Los archivos de la \
             raíz (manifest.json, pack_icon.png...) van a __root__.brarchive; activa \
             \"Dejar sueltos\" (--skip-root) para que queden fuera, como en un pack de Mojang.",
        );
        ui.add_space(10.0);

        ui.strong("Listar");
        ui.label("Muestra el nombre y tamaño de cada entrada sin extraer nada.");
        ui.add_space(10.0);

        ui.strong("Opciones");
        ui.label("--recursive: trabaja con un paquete entero en vez de un solo archivo.");
        ui.label("--skip-root: (codificar) deja sueltos los archivos de la raíz.");
        ui.label("--dedup: (codificar) guarda una sola vez el contenido idéntico.");
        ui.label("--pretty: (decodificar) JSON con sangría de 2 espacios en lugar de minificado.");
        ui.label("--overwrite: (decodificar) reemplaza archivos existentes.");
        ui.label("--delete-source: borra los originales cuando termina bien.");
        ui.add_space(10.0);

        ui.strong("Comandos equivalentes (CLI)");
        ui.monospace("brarchive decode archivo.brarchive carpeta/ --pretty");
        ui.monospace("brarchive decode mi_pack --recursive --overwrite");
        ui.monospace("brarchive encode carpeta/ salida.brarchive --dedup");
        ui.monospace("brarchive encode mi_pack --recursive --skip-root");
        ui.monospace("brarchive list archivo.brarchive");
        ui.add_space(10.0);

        ui.strong("Formato binario (resumen)");
        ui.label(
            "Cabecera de 16 bytes (magia 0x267052A0B125277D, nº de entradas, versión 1), luego \
             256 bytes por entrada (longitud del nombre, nombre de 247 bytes, offset y tamaño del \
             contenido) y al final el contenido. Todo en little-endian. Más detalles en FORMAT.md.",
        );
        ui.add_space(10.0);

        ui.strong("Seguridad");
        ui.label(
            "Al extraer se rechazan archivos con rutas peligrosas (por ejemplo \"..\" o rutas \
             absolutas), para que un .brarchive manipulado no pueda escribir fuera de la carpeta \
             de salida.",
        );
    }
}

impl eframe::App for BrArchiveApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_worker();
        self.handle_dropped_files(ctx);
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        egui::TopBottomPanel::top("tabs").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (tab, label) in Tab::ALL {
                    ui.selectable_value(&mut self.tab, tab, label);
                }
            });
            ui.add_space(4.0);
        });

        egui::TopBottomPanel::bottom("log_panel")
            .resizable(true)
            .default_height(190.0)
            .min_height(90.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.strong("Registro");
                    if ui.button("Limpiar").clicked() {
                        self.log.clear();
                    }
                    if ui.button("Copiar").clicked() {
                        let text = self
                            .log
                            .iter()
                            .map(|(_, line)| line.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(text);
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for (level, line) in &self.log {
                            let color = match level {
                                Level::Info => ui.visuals().text_color(),
                                Level::Ok => GREEN,
                                Level::Warn => YELLOW,
                                Level::Error => RED,
                            };
                            ui.label(RichText::new(line.as_str()).monospace().color(color));
                        }
                    });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match self.tab {
                    Tab::Decode => self.ui_decode(ui, ctx),
                    Tab::Encode => self.ui_encode(ui, ctx),
                    Tab::List => self.ui_list(ui, ctx),
                    Tab::Help => self.ui_help(ui),
                });
        });
    }
}
