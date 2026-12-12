use qingyan::{config::Settings, engine, ui, voice};
use std::{env, path::Path, process::ExitCode, time::Instant};

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_else(|| "settings".into());
    match cmd.as_str() {
        "prepare" => qingyan::keyboard::prepare()?,
        "apply-update" => qingyan::install::update::apply(args.next().as_deref())?,
        "install" => qingyan::install::run(args.collect()).map_err(|e| e.to_string())?,
        "engine" => engine::run()?,
        "welcome" => ui::run(if qingyan::install::enabled() {
            "settings"
        } else {
            "setup"
        }),
        "updates" | "setup" | "settings" | "lab" | "phrases" | "preferences" => ui::run(&cmd),
        "hud" => ui::hud(),
        "speech-worker" => voice::worker().map_err(|e| e.to_string())?,
        "replay" => {
            let path = args.next().ok_or("请指定音频文件")?;
            let prefs = Settings {
                asr: args.next().unwrap_or_else(|| "sense".into()),
                learn: false,
                use_context: false,
                ..Settings::default()
            };
            let start = Instant::now();
            let job = voice::replay(&prefs, Path::new(&path)).map_err(|e| e.to_string())?;
            let mut first = None;
            for event in job.events.iter() {
                match event {
                    voice::Event::Partial(s) if !s.is_empty() => {
                        first.get_or_insert_with(|| start.elapsed().as_millis());
                    }
                    voice::Event::Finished {
                        raw,
                        text,
                        notice,
                        timing,
                        ..
                    } => {
                        println!(
                            "{}",
                            serde_json::json!({"timing":timing,"first_ms":first,"total_ms":start.elapsed().as_millis(),"raw":raw,"text":text,"notice":notice})
                        );
                        return Ok(());
                    }
                    voice::Event::Error(e) => return Err(e),
                    _ => (),
                }
            }
            return Err("回放中断".into());
        }
        "--version" => println!("轻言 {}", env!("CARGO_PKG_VERSION")),
        _ => {
            return Err(
                "用法　qingtype [welcome | updates | setup | settings | preferences | lab | phrases | engine | replay]".into(),
            );
        }
    }
    Ok(())
}
fn main() -> ExitCode {
    unsafe {
        libc::umask(0o077);
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}
