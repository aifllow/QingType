#[path = "voice_path/risk.rs"]
mod risk;
use risk::{Observation, objective};
use std::io::{self, BufRead, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let (alpha, batch): (f64, Vec<Vec<Observation>>) = serde_json::from_str(&line?)?;
        let values = batch
            .iter()
            .map(|arcs| objective(arcs, alpha))
            .collect::<Result<Vec<_>, _>>()?;
        serde_json::to_writer(&mut out, &values)?;
        writeln!(out)?;
        out.flush()?;
    }
    Ok(())
}
