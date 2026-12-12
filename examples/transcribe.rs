use std::io;
fn main() -> io::Result<()> {
    qingyan::voice::transcribe(io::stdin().lines().map_while(Result::ok))
}
