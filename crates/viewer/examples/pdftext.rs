//! Prints the lines of PDFs and where they are; for trying the reader by hand.
#![expect(clippy::print_stdout, reason = "a command-line tool")]

fn main() {
    for file in std::env::args_os().skip(1) {
        let began = std::time::Instant::now();
        let (mut pages, mut lines) = (0, 0);
        let result = arke_viewer::pdf::read(file.as_ref(), |page, text| {
            pages += 1;
            lines += text.len();
            if page == 0 {
                for line in text.iter().take(25) {
                    let b = line.bounds.map(|c| (c * 1000.).round() / 10.);
                    println!("{b:?} {:?}", line.text);
                }
            }
            true
        });
        println!(
            "{file:?}: {pages} pages {lines} lines {result:?} {:?}",
            began.elapsed()
        );
    }
}
