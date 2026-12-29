//! Reads the text in a picture of a piece of the game, with the models built in, so there
//! is nothing to install and nothing leaves the computer.

use std::sync::OnceLock;

use anyhow::{Context as _, Result, anyhow};
use image::RgbImage;
use image::imageops::{FilterType, resize};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem as _};
use rten::Model;

static DETECTION: &[u8] = include_bytes!("../assets/ocr/text-detection.onnx");
static RECOGNITION: &[u8] = include_bytes!("../assets/ocr/text-recognition.onnx");

/// How much the picture is grown for each reading. The game's text is small, and which size
/// is read right differs from name to name, so both readings count.
const SIZES: [u32; 2] = [2, 1];
/// Wider or taller than this it is read as it is: that is a screen and not a row.
const LARGE: u32 = 1600;

/// A word and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Word {
    pub text: String,
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

/// Words that stand together, as in one column of the overview.
pub(crate) type Cell = Vec<String>;
/// The cells next to each other, from the left.
pub(crate) type Line = Vec<Cell>;

fn engine() -> Result<&'static OcrEngine> {
    static ENGINE: OnceLock<Result<OcrEngine, String>> = OnceLock::new();
    let engine = ENGINE.get_or_init(|| {
        let load = || -> Result<OcrEngine> {
            OcrEngine::new(OcrEngineParams {
                detection_model: Some(Model::load_static_slice(DETECTION)?),
                recognition_model: Some(Model::load_static_slice(RECOGNITION)?),
                ..Default::default()
            })
            .map_err(|err| anyhow!("{err}"))
        };
        load().map_err(|err| err.to_string())
    });
    engine.as_ref().map_err(|err| anyhow!("{err}"))
}

/// What the picture says, once for each size it is read at.
pub(crate) fn read(picture: &RgbImage) -> Result<Vec<Vec<Line>>> {
    let engine = engine().context("could not load the text recognition")?;
    let (width, height) = picture.dimensions();
    let sizes = if width.max(height) > LARGE {
        &[1]
    } else {
        &SIZES[..]
    };
    let readings = sizes.iter().map(|by| {
        let grown = resize(picture, width * by, height * by, FilterType::CatmullRom);
        words(engine, &grown).map(lines)
    });
    readings.collect()
}

fn words(engine: &OcrEngine, picture: &RgbImage) -> Result<Vec<Word>> {
    let source = ImageSource::from_bytes(picture.as_raw(), picture.dimensions())?;
    let input = engine.prepare_input(source)?;
    let found = engine.detect_words(&input)?;
    let found = engine.find_text_lines(&input, &found);
    let read = engine.recognize_text(&input, &found)?;
    let mut words = Vec::new();
    for line in read.iter().flatten() {
        words.extend(line.words().map(|word| {
            let at = word.bounding_rect();
            Word {
                text: word.to_string(),
                left: at.left(),
                right: at.right(),
                top: at.top(),
                bottom: at.bottom(),
            }
        }));
    }
    Ok(words)
}

/// Words put together as they stand: those at one height are a line, and a gap wider than
/// the line is tall starts another cell.
fn lines(mut words: Vec<Word>) -> Vec<Line> {
    words.sort_by_key(|word| word.top + word.bottom);
    let mut rows: Vec<Vec<Word>> = Vec::new();
    for word in words {
        let middle = i32::midpoint(word.top, word.bottom);
        match rows.last_mut() {
            Some(row)
                if row
                    .iter()
                    .any(|had| (had.top..had.bottom).contains(&middle)) =>
            {
                row.push(word);
            }
            _ => rows.push(vec![word]),
        }
    }
    let line = |mut row: Vec<Word>| {
        row.sort_by_key(|word| word.left);
        let tall = row.iter().map(|word| word.bottom - word.top).max();
        let tall = tall.unwrap_or_default();
        let mut cells: Line = Vec::new();
        let mut end = None;
        for word in row {
            match cells.last_mut() {
                Some(cell) if end.is_some_and(|end| word.left - end <= tall) => {
                    cell.push(word.text);
                }
                _ => cells.push(vec![word.text]),
            }
            end = Some(word.right);
        }
        cells
    };
    rows.into_iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, left: i32, top: i32) -> Word {
        let long = i32::try_from(text.len()).expect("short");
        Word {
            text: text.into(),
            left,
            right: left + long * 6,
            top,
            bottom: top + 12,
        }
    }

    #[test]
    fn words_are_put_together_as_they_stand() {
        // Out of order, and not quite level, as they come.
        let read = lines(vec![
            word("Loki", 120, 1),
            word("Bell", 34, 0),
            word("23", 0, 20),
            word("Anna", 4, 2),
            word("km", 16, 20),
        ]);
        let cells = |cells: &[&[&str]]| -> Line {
            let cell = |cell: &&[&str]| cell.iter().map(ToString::to_string).collect();
            cells.iter().map(cell).collect()
        };
        assert_eq!(
            read,
            [
                cells(&[&["Anna", "Bell"], &["Loki"]]),
                cells(&[&["23", "km"]])
            ]
        );
    }

    #[test]
    fn a_row_of_the_overview_is_read() {
        let row = include_bytes!("../assets/ocr/test-row.png");
        let row = image::load_from_memory(row).expect("a picture").to_rgb8();
        for reading in read(&row).expect("reads") {
            let cells = reading.concat();
            assert!(
                cells.contains(&vec!["Anna".into(), "Bell".into()]),
                "{cells:?}"
            );
            assert!(cells.contains(&vec!["Loki".into()]), "{cells:?}");
        }
    }
}
