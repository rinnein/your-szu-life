use base64::{engine::general_purpose::STANDARD, Engine};
use des::cipher::{BlockCipherEncrypt, KeyInit};
use image::{DynamicImage, GrayImage, Luma};
use imageproc::geometric_transformations::{rotate_about_center, Border, Interpolation};
use std::collections::HashMap;

// The school DES operates on four UTF-16 code units per block, then base64-encodes
// uppercase hexadecimal ciphertext. This is not UTF-8 DES or standard 3DES.
pub fn password(value: &str) -> String {
    let units: Vec<u16> = value.encode_utf16().collect();
    let mut encoded = String::new();
    for part in units.chunks(4) {
        let mut block = [0u8; 8];
        for (i, u) in part.iter().enumerate() {
            block[i * 2..i * 2 + 2].copy_from_slice(&u.to_be_bytes());
        }
        for key in ["this", "password", "is"] {
            let units: Vec<u16> = key.encode_utf16().collect();
            for chunk in units.chunks(4) {
                let mut bytes = [0u8; 8];
                for (i, u) in chunk.iter().enumerate() {
                    bytes[i * 2..i * 2 + 2].copy_from_slice(&u.to_be_bytes());
                }
                // The deployed JS uses a nonstandard PC-1 ordering. Remap the key
                // into standard DES PC-1 order; rounds/S-boxes remain RustCrypto DES.
                const PC1: [usize; 56] = [
                    56, 48, 40, 32, 24, 16, 8, 0, 57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26,
                    18, 10, 2, 59, 51, 43, 35, 62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29,
                    21, 13, 5, 60, 52, 44, 36, 28, 20, 12, 4, 27, 19, 11, 3,
                ];
                let mut remapped = [0u8; 8];
                for (i, to) in PC1.iter().enumerate() {
                    let from = 8 * (7 - i % 8) + i / 8;
                    let bit = (bytes[from / 8] >> (7 - from % 8)) & 1;
                    remapped[to / 8] |= bit << (7 - to % 8);
                }
                let cipher = des::Des::new_from_slice(&remapped).unwrap();
                cipher.encrypt_block((&mut block).into());
            }
        }
        for byte in block {
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    STANDARD.encode(encoded)
}

const CAPTCHA_WIDTH: u32 = 250;
const CAPTCHA_HEIGHT: u32 = 80;
const MAX_IMAGE_BYTES: usize = 1024 * 1024;
const TARGET_BAND: (u32, u32, u32, u32) = (2, 14, 82, 132);
const TARGET_CELLS: [(u32, u32); 4] = [(81, 94), (94, 107), (107, 120), (120, 133)];
const CANDIDATE_MERGE_GAP: u32 = 2;
const CANDIDATE_THRESHOLD: u8 = 160;
const EXACT_MARGIN: f64 = 0.12;
const SIMILARITY_MARGIN: f64 = 0.18;
const SIMILARITY_PAIR_FLOOR: f64 = 0.10;
const SIMILARITY_ASSIGNMENT_FLOOR: f64 = 0.25;
const ROTATION_ANGLES: [i8; 10] = [12, -12, 6, -6, 18, -18, 4, -4, 24, -24];
const TARGET_ROTATION_ANGLES: [i8; 6] = [6, -6, 12, -12, 18, -18];

fn append_interval(ranges: &mut Vec<(u32, u32)>, left: u32, right: u32, merge_gap: u32) {
    if let Some(last) = ranges.last_mut() {
        if left - last.1 <= merge_gap {
            last.1 = right;
            return;
        }
    }
    ranges.push((left, right));
}

fn intervals(
    image: &GrayImage,
    top: u32,
    bottom: u32,
    from: u32,
    to: u32,
    min_ink: u32,
    merge_gap: u32,
    min_width: u32,
) -> Vec<(u32, u32)> {
    let mut ranges = vec![];
    let mut start = None;
    for x in from..to {
        let ink = (top..bottom)
            .filter(|y| image.get_pixel(x, *y)[0] < CANDIDATE_THRESHOLD)
            .count() as u32;
        let active = ink >= min_ink;
        if active {
            if start.is_none() {
                start = Some(x);
            }
        } else if let Some(left) = start.take() {
            append_interval(&mut ranges, left, x, merge_gap);
        }
    }
    if let Some(left) = start {
        append_interval(&mut ranges, left, to, merge_gap);
    }
    ranges
        .into_iter()
        .filter(|(left, right)| right - left >= min_width)
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecognitionError {
    Structure,
    Uncertain,
    ModelMissing,
}

#[derive(Clone, Copy, Debug)]
struct BoxRect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl BoxRect {
    fn center(&self) -> [u32; 2] {
        [self.x + self.w / 2, self.y + self.h / 2]
    }

    fn contains(&self, point: &[u32; 2]) -> bool {
        point[0] >= self.x
            && point[0] < self.x + self.w
            && point[1] >= self.y
            && point[1] < self.y + self.h
    }
}

fn segmentation(image: &DynamicImage) -> Result<(Vec<BoxRect>, Vec<BoxRect>), RecognitionError> {
    if image.width() != CAPTCHA_WIDTH || image.height() != CAPTCHA_HEIGHT {
        return Err(RecognitionError::Structure);
    }
    let gray = image.to_luma8();
    let (top, bottom, _, _) = TARGET_BAND;
    let mut targets = Vec::with_capacity(4);
    for (left, right) in TARGET_CELLS {
        let columns = (left..right)
            .filter(|x| (top..bottom).any(|y| gray.get_pixel(*x, y)[0] < 140))
            .collect::<Vec<_>>();
        let (Some(first), Some(last)) = (columns.first(), columns.last()) else {
            return Err(RecognitionError::Structure);
        };
        targets.push(BoxRect {
            x: *first,
            y: top,
            w: last - first + 1,
            h: bottom - top,
        });
    }
    if targets.iter().any(|target| target.w < 3) {
        return Err(RecognitionError::Structure);
    }
    let mut boxes = vec![];
    for (left, right) in intervals(&gray, 32, 72, 0, CAPTCHA_WIDTH, 1, CANDIDATE_MERGE_GAP, 4) {
        if !(8..=60).contains(&(right - left)) {
            continue;
        }
        let rows = (28..76)
            .filter(|y| {
                (left..right)
                    .filter(|x| gray.get_pixel(*x, *y)[0] < CANDIDATE_THRESHOLD)
                    .count()
                    >= 2
            })
            .collect::<Vec<_>>();
        if let (Some(top), Some(bottom)) = (rows.first(), rows.last()) {
            if bottom - top + 1 >= 10 {
                boxes.push(BoxRect {
                    x: left,
                    y: *top,
                    w: right - left,
                    h: bottom - top + 1,
                });
            }
        }
    }
    if boxes.len() < 4 {
        return Err(RecognitionError::Structure);
    }
    Ok((targets, boxes))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variant {
    Raw,
    Binary,
    Inverse,
    Large,
    Threshold,
    ThresholdInverse,
    Rotate(i8),
}

#[derive(Clone, Debug)]
struct Reading {
    text: String,
    probability: f32,
    alternatives: Vec<(String, f32)>,
}

#[derive(Clone, Debug)]
struct Glyph {
    rect: BoxRect,
    readings: Vec<Reading>,
    tried: Vec<Variant>,
}

impl Glyph {
    fn new(rect: BoxRect) -> Self {
        Self {
            rect,
            readings: Vec::new(),
            tried: Vec::new(),
        }
    }

    fn ensure(&mut self, image: &DynamicImage, variant: Variant) {
        if self.tried.contains(&variant) {
            return;
        }
        self.tried.push(variant);
        if let Some(reading) = read_variant(image, self.rect, variant) {
            self.readings.push(reading);
        }
    }

    fn votes(&self, text: &str) -> usize {
        self.readings
            .iter()
            .filter(|reading| reading.text == text)
            .count()
    }

    fn profile(&self) -> HashMap<&str, f32> {
        let mut map: HashMap<&str, f32> = HashMap::new();
        for reading in &self.readings {
            let mut seen_primary = false;
            for (text, probability) in &reading.alternatives {
                if text == &reading.text {
                    seen_primary = true;
                }
                let entry = map.entry(text.as_str()).or_insert(0.0);
                if *probability > *entry {
                    *entry = *probability;
                }
            }
            if !seen_primary {
                let entry = map.entry(reading.text.as_str()).or_insert(0.0);
                if reading.probability > *entry {
                    *entry = reading.probability;
                }
            }
        }
        map
    }
}

fn otsu_binary(gray: &GrayImage, invert: bool) -> GrayImage {
    let level = imageproc::contrast::otsu_level(gray);
    let mut out = GrayImage::new(gray.width(), gray.height());
    for (x, y, pixel) in gray.enumerate_pixels() {
        let dark = pixel[0] <= level;
        out.put_pixel(x, y, Luma([if dark ^ invert { 0 } else { 255 }]));
    }
    out
}

fn fixed_binary(gray: &GrayImage, level: u8, invert: bool) -> GrayImage {
    let mut out = GrayImage::new(gray.width(), gray.height());
    for (x, y, pixel) in gray.enumerate_pixels() {
        let dark = pixel[0] <= level;
        out.put_pixel(x, y, Luma([if dark ^ invert { 0 } else { 255 }]));
    }
    out
}

fn glyph_canvas(gray: &GrayImage, scale: u32, padding: u32) -> DynamicImage {
    let resized = DynamicImage::ImageLuma8(gray.clone()).resize_exact(
        gray.width() * scale,
        gray.height() * scale,
        image::imageops::FilterType::CatmullRom,
    );
    let mut canvas = DynamicImage::ImageLuma8(GrayImage::from_pixel(
        resized.width() + padding * 2,
        resized.height() + padding * 2,
        Luma([255]),
    ));
    image::imageops::overlay(
        &mut canvas,
        &resized,
        i64::from(padding),
        i64::from(padding),
    );
    canvas
}

fn rotate_gray(gray: &GrayImage, degrees: f32) -> GrayImage {
    let width = gray.width() as f32;
    let height = gray.height() as f32;
    let side = (width * width + height * height).sqrt().ceil() as u32 + 6;
    let mut canvas = GrayImage::from_pixel(side, side, Luma([255]));
    image::imageops::overlay(
        &mut canvas,
        gray,
        i64::from((side - gray.width()) / 2),
        i64::from((side - gray.height()) / 2),
    );
    rotate_about_center(
        &canvas,
        degrees.to_radians(),
        Interpolation::Bilinear,
        Border::Constant(Luma([255])),
    )
}

fn trim_ink(gray: &GrayImage) -> Option<GrayImage> {
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0;
    let mut max_y = 0;
    for (x, y, pixel) in gray.enumerate_pixels() {
        if pixel[0] < 200 {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    if min_x == u32::MAX {
        return None;
    }
    let width = max_x - min_x + 1;
    let height = max_y - min_y + 1;
    Some(image::imageops::crop_imm(gray, min_x, min_y, width, height).to_image())
}

fn normalize_reading(reading: szu_runtime::ocr::OcrReading) -> Option<Reading> {
    let text: String = reading
        .text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if text.chars().count() != 1 {
        return None;
    }
    let ch = text.chars().next()?.to_string();
    let info = reading
        .chars
        .iter()
        .find(|c| c.text == ch)
        .or_else(|| reading.chars.first());
    let probability = info.map(|c| c.probability).unwrap_or(0.0);
    let mut alternatives: Vec<(String, f32)> = info
        .map(|c| {
            c.alternatives
                .iter()
                .map(|a| (a.text.clone(), a.probability))
                .collect()
        })
        .unwrap_or_default();
    if !alternatives.iter().any(|(text, _)| text == &ch) {
        alternatives.push((ch.clone(), probability));
    }
    alternatives.sort_by(|a, b| b.1.total_cmp(&a.1));
    alternatives.truncate(8);
    Some(Reading {
        text: ch,
        probability,
        alternatives,
    })
}

fn read_variant(image: &DynamicImage, rect: BoxRect, variant: Variant) -> Option<Reading> {
    let crop = image.crop_imm(rect.x, rect.y, rect.w, rect.h).to_luma8();
    let canvas = match variant {
        Variant::Raw => glyph_canvas(&crop, 5, 14),
        Variant::Binary => glyph_canvas(&otsu_binary(&crop, false), 6, 16),
        Variant::Inverse => glyph_canvas(&otsu_binary(&crop, true), 6, 16),
        Variant::Large => glyph_canvas(&crop, 8, 18),
        Variant::Threshold => glyph_canvas(&fixed_binary(&crop, 160, false), 6, 16),
        Variant::ThresholdInverse => glyph_canvas(&fixed_binary(&crop, 160, true), 6, 16),
        Variant::Rotate(angle) => {
            let rotated = rotate_gray(&crop, f32::from(angle));
            let trimmed = trim_ink(&rotated).unwrap_or(rotated);
            glyph_canvas(&trimmed, 5, 14)
        }
    };
    let reading = szu_runtime::ocr::recognize_reading(&canvas).ok()?;
    normalize_reading(reading)
}

fn exact_pair_score(target: &Glyph, candidate: &Glyph) -> Option<f64> {
    let mut best: Option<f64> = None;
    for target_read in &target.readings {
        for candidate_read in &candidate.readings {
            if target_read.text != candidate_read.text {
                continue;
            }
            let probability =
                (f64::from(target_read.probability) + f64::from(candidate_read.probability)) / 2.0;
            let votes = (target.votes(&target_read.text) + candidate.votes(&candidate_read.text))
                .min(8) as f64;
            let score = 1.0 + probability + 0.02 * votes;
            if best.is_none_or(|current| score > current) {
                best = Some(score);
            }
        }
    }
    best
}

fn probability_similarity(target: &Glyph, candidate: &Glyph) -> f64 {
    let target_profile = target.profile();
    let candidate_profile = candidate.profile();
    let mut best = 0.0_f64;
    for (text, target_probability) in &target_profile {
        let Some(candidate_probability) = candidate_profile.get(text) else {
            continue;
        };
        let similarity =
            (f64::from(*target_probability) * f64::from(*candidate_probability)).sqrt();
        if similarity > best {
            best = similarity;
        }
    }
    best
}

#[derive(Clone)]
struct Assignment {
    score: f64,
    boxes: Vec<usize>,
}

fn push_top(solutions: &mut Vec<Assignment>, solution: Assignment) {
    solutions.push(solution);
    solutions.sort_by(|a, b| b.score.total_cmp(&a.score));
    solutions.truncate(2);
}

fn accept_solution(solutions: Vec<Assignment>, margin: f64) -> Option<Vec<usize>> {
    let best = solutions.first()?;
    if let Some(second) = solutions.get(1) {
        if best.score - second.score < margin {
            return None;
        }
    }
    Some(best.boxes.clone())
}

fn exact_search(
    targets: &[&Glyph],
    boxes: &[&Glyph],
    box_ids: &[usize],
    used: &mut [bool],
    chosen: &mut Vec<usize>,
    score: f64,
    index: usize,
    solutions: &mut Vec<Assignment>,
) {
    if index == targets.len() {
        push_top(
            solutions,
            Assignment {
                score,
                boxes: chosen.clone(),
            },
        );
        return;
    }
    for (position, &box_id) in box_ids.iter().enumerate() {
        if used[position] {
            continue;
        }
        let Some(value) = exact_pair_score(targets[index], boxes[position]) else {
            continue;
        };
        used[position] = true;
        chosen.push(box_id);
        exact_search(
            targets,
            boxes,
            box_ids,
            used,
            chosen,
            score + value,
            index + 1,
            solutions,
        );
        chosen.pop();
        used[position] = false;
    }
}

fn similarity_search(
    scores: &[Vec<Option<f64>>],
    box_ids: &[usize],
    used: &mut [bool],
    chosen: &mut Vec<usize>,
    score: f64,
    solutions: &mut Vec<Assignment>,
) {
    let index = chosen.len();
    if index == scores.len() {
        push_top(
            solutions,
            Assignment {
                score,
                boxes: chosen.clone(),
            },
        );
        return;
    }
    for (position, &box_id) in box_ids.iter().enumerate() {
        if used[position] {
            continue;
        }
        let Some(value) = scores[index][position] else {
            continue;
        };
        used[position] = true;
        chosen.push(box_id);
        similarity_search(scores, box_ids, used, chosen, score + value, solutions);
        chosen.pop();
        used[position] = false;
    }
}

pub(super) struct Prepared {
    image: DynamicImage,
    targets: Vec<Glyph>,
    boxes: Vec<Glyph>,
}

impl Prepared {
    pub(super) fn new(bytes: &[u8]) -> Result<Self, RecognitionError> {
        if szu_runtime::ocr::status()
            .map(|s| s.status != "ready")
            .unwrap_or(true)
        {
            return Err(RecognitionError::ModelMissing);
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(RecognitionError::Structure);
        }
        let image = image::load_from_memory(bytes).map_err(|_| RecognitionError::Structure)?;
        let (targets, boxes) = segmentation(&image)?;
        Ok(Self {
            image,
            targets: targets.into_iter().map(Glyph::new).collect(),
            boxes: boxes.into_iter().map(Glyph::new).collect(),
        })
    }

    fn exact_solution(&self, first_target: usize, box_indices: &[usize]) -> Option<Vec<usize>> {
        let targets: Vec<&Glyph> = self.targets[first_target..].iter().collect();
        if box_indices.len() < targets.len() {
            return None;
        }
        let boxes: Vec<&Glyph> = box_indices
            .iter()
            .map(|&index| &self.boxes[index])
            .collect();
        let mut solutions = Vec::new();
        let mut used = vec![false; box_indices.len()];
        let mut chosen = Vec::new();
        exact_search(
            &targets,
            &boxes,
            box_indices,
            &mut used,
            &mut chosen,
            0.0,
            0,
            &mut solutions,
        );
        accept_solution(solutions, EXACT_MARGIN)
    }

    fn similarity_solution(
        &self,
        first_target: usize,
        box_indices: &[usize],
    ) -> Option<Vec<usize>> {
        let targets: Vec<&Glyph> = self.targets[first_target..].iter().collect();
        if box_indices.len() < targets.len() {
            return None;
        }
        let boxes: Vec<&Glyph> = box_indices
            .iter()
            .map(|&index| &self.boxes[index])
            .collect();
        let scores: Vec<Vec<Option<f64>>> = targets
            .iter()
            .map(|target| {
                boxes
                    .iter()
                    .map(|candidate| {
                        let similarity = probability_similarity(target, candidate);
                        (similarity >= SIMILARITY_PAIR_FLOOR).then_some(similarity)
                    })
                    .collect()
            })
            .collect();
        let mut solutions = Vec::new();
        let mut used = vec![false; box_indices.len()];
        let mut chosen = Vec::new();
        similarity_search(
            &scores,
            box_indices,
            &mut used,
            &mut chosen,
            0.0,
            &mut solutions,
        );
        let best = solutions.first()?;
        let average = best.score / targets.len().max(1) as f64;
        if average < SIMILARITY_ASSIGNMENT_FLOOR {
            return None;
        }
        if let Some(second) = solutions.get(1) {
            if best.score - second.score < SIMILARITY_MARGIN * targets.len() as f64 {
                return None;
            }
        }
        Some(best.boxes.clone())
    }

    fn ensure_raw(&mut self, first_target: usize, box_indices: &[usize]) {
        for index in first_target..self.targets.len() {
            self.targets[index].ensure(&self.image, Variant::Raw);
        }
        for &index in box_indices {
            self.boxes[index].ensure(&self.image, Variant::Raw);
        }
    }

    fn ensure_basic(&mut self, first_target: usize, box_indices: &[usize]) {
        for index in first_target..self.targets.len() {
            for variant in [
                Variant::Binary,
                Variant::Inverse,
                Variant::Large,
                Variant::Threshold,
                Variant::ThresholdInverse,
            ] {
                self.targets[index].ensure(&self.image, variant);
            }
        }
        for &index in box_indices {
            self.boxes[index].ensure(&self.image, Variant::Binary);
            self.boxes[index].ensure(&self.image, Variant::Inverse);
        }
    }

    fn solve(
        &mut self,
        first_target: usize,
        box_indices: &[usize],
    ) -> Result<Vec<usize>, RecognitionError> {
        if first_target >= self.targets.len()
            || box_indices.len() < self.targets.len() - first_target
        {
            return Err(RecognitionError::Structure);
        }
        self.ensure_raw(first_target, box_indices);
        if let Some(solution) = self.exact_solution(first_target, box_indices) {
            return Ok(solution);
        }
        self.ensure_basic(first_target, box_indices);
        if let Some(solution) = self.exact_solution(first_target, box_indices) {
            return Ok(solution);
        }
        if let Some(solution) = self.similarity_solution(first_target, box_indices) {
            return Ok(solution);
        }
        for angle in ROTATION_ANGLES {
            for &index in box_indices {
                self.boxes[index].ensure(&self.image, Variant::Rotate(angle));
            }
            if let Some(solution) = self.exact_solution(first_target, box_indices) {
                return Ok(solution);
            }
            if let Some(solution) = self.similarity_solution(first_target, box_indices) {
                return Ok(solution);
            }
        }
        let unread_targets = (first_target..self.targets.len())
            .filter(|&index| self.targets[index].readings.is_empty())
            .collect::<Vec<_>>();
        for angle in TARGET_ROTATION_ANGLES {
            for &index in &unread_targets {
                self.targets[index].ensure(&self.image, Variant::Rotate(angle));
            }
            if let Some(solution) = self.exact_solution(first_target, box_indices) {
                return Ok(solution);
            }
            if let Some(solution) = self.similarity_solution(first_target, box_indices) {
                return Ok(solution);
            }
        }
        Err(RecognitionError::Uncertain)
    }

    pub(super) fn recognize_next(
        &mut self,
        accepted: &[[u32; 2]],
    ) -> Result<[u32; 2], RecognitionError> {
        if accepted.len() >= self.targets.len() {
            return Err(RecognitionError::Structure);
        }
        let box_indices = self
            .boxes
            .iter()
            .enumerate()
            .filter(|(_, glyph)| !accepted.iter().any(|point| glyph.rect.contains(point)))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let assignment = self.solve(accepted.len(), &box_indices)?;
        let box_index = *assignment.first().ok_or(RecognitionError::Structure)?;
        Ok(self.boxes[box_index].rect.center())
    }

    pub(super) fn recognize_all(&mut self) -> Result<Vec<[u32; 2]>, RecognitionError> {
        let box_indices = (0..self.boxes.len()).collect::<Vec<_>>();
        let assignment = self.solve(0, &box_indices)?;
        let points = assignment
            .iter()
            .map(|&index| self.boxes[index].rect.center())
            .collect::<Vec<_>>();
        coordinates(&points).map_err(|_| RecognitionError::Uncertain)?;
        Ok(points)
    }
}

pub fn recognize(bytes: &[u8]) -> Result<Vec<[u32; 2]>, RecognitionError> {
    let mut prepared = Prepared::new(bytes)?;
    prepared.recognize_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "loads the OCR model; synthetic accuracy benchmark"]
    fn synthetic_benchmark() {
        let samples: [&[u8]; 6] = [
            include_bytes!("fixtures/captcha/0.png"),
            include_bytes!("fixtures/captcha/1.png"),
            include_bytes!("fixtures/captcha/2.png"),
            include_bytes!("fixtures/captcha/3.png"),
            include_bytes!("fixtures/captcha/4.png"),
            include_bytes!("fixtures/captcha/5.png"),
        ];
        let start = std::time::Instant::now();
        let mut correct = 0;
        let mut rejected = 0;
        for sample in samples {
            match recognize(sample) {
                Ok(points) => {
                    println!("sample points: {points:?}");
                    if points.iter().zip([1, 3, 0, 2]).all(|(p, j)| {
                        p[0] >= 10 + 58 * j && p[0] <= 38 + 58 * j && p[1] >= 30 && p[1] <= 58
                    }) {
                        correct += 1;
                    }
                }
                Err(error) => {
                    println!("sample rejected: {error:?}");
                    rejected += 1;
                }
            }
        }
        println!(
            "synthetic: correct={correct}/6 rejected={rejected}/6 elapsed_ms={}",
            start.elapsed().as_millis()
        );
    }
    fn skewed_fixture(sample: &[u8], angles: [f32; 4]) -> Vec<u8> {
        let image = image::load_from_memory(sample).unwrap();
        let (_, boxes) = segmentation(&image).unwrap();
        let mut out = image.to_rgb8();
        for (rect, angle) in boxes.iter().zip(angles) {
            for y in rect.y.saturating_sub(8)..(rect.y + rect.h + 8).min(80) {
                for x in rect.x.saturating_sub(8)..(rect.x + rect.w + 8).min(250) {
                    out.put_pixel(x, y, image::Rgb([255, 255, 255]));
                }
            }
            let crop = image.crop_imm(rect.x, rect.y, rect.w, rect.h).to_luma8();
            let rotated = rotate_gray(&crop, angle);
            let trimmed = trim_ink(&rotated).unwrap_or(rotated);
            let x0 = rect.x + rect.w / 2 - trimmed.width() / 2;
            let y0 = rect.y + rect.h / 2 - trimmed.height() / 2;
            for (x, y, pixel) in trimmed.enumerate_pixels() {
                let px = x0 + x;
                let py = y0 + y;
                if px < 250 && py < 80 {
                    let value = pixel[0];
                    out.put_pixel(px, py, image::Rgb([value, value, value]));
                }
            }
        }
        let mut bytes = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(out)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }
    #[test]
    #[ignore = "loads the OCR model; synthetic skew benchmark"]
    fn synthetic_skew_benchmark() {
        let samples: [&[u8]; 6] = [
            include_bytes!("fixtures/captcha/0.png"),
            include_bytes!("fixtures/captcha/1.png"),
            include_bytes!("fixtures/captcha/2.png"),
            include_bytes!("fixtures/captcha/3.png"),
            include_bytes!("fixtures/captcha/4.png"),
            include_bytes!("fixtures/captcha/5.png"),
        ];
        let patterns: [[f32; 4]; 3] = [
            [10.0, -10.0, 10.0, -10.0],
            [18.0, -18.0, 18.0, -18.0],
            [24.0, -24.0, 24.0, -24.0],
        ];
        for (pi, pattern) in patterns.iter().enumerate() {
            let start = std::time::Instant::now();
            let mut correct = 0;
            let mut rejected = 0;
            for sample in samples {
                let skewed = skewed_fixture(sample, *pattern);
                match recognize(&skewed) {
                    Ok(points) => {
                        if points.iter().zip([1, 3, 0, 2]).all(|(p, j)| {
                            p[0] >= 10 + 58 * j && p[0] <= 38 + 58 * j && p[1] >= 30 && p[1] <= 58
                        }) {
                            correct += 1;
                        } else {
                            println!("pattern {pi} wrong points: {points:?}");
                        }
                    }
                    Err(error) => {
                        println!("pattern {pi} rejected: {error:?}");
                        rejected += 1;
                    }
                }
            }
            println!(
                "skew pattern {pi}: correct={correct}/6 rejected={rejected}/6 elapsed_ms={}",
                start.elapsed().as_millis()
            );
        }
    }
    #[test]
    #[ignore = "loads the OCR model; incremental and batch recognition must agree"]
    fn synthetic_incremental_matches_batch() {
        for (si, sample) in [
            include_bytes!("fixtures/captcha/0.png").as_slice(),
            include_bytes!("fixtures/captcha/4.png").as_slice(),
            include_bytes!("fixtures/captcha/5.png").as_slice(),
        ]
        .into_iter()
        .enumerate()
        {
            let batch = recognize(sample).unwrap();
            let mut prepared = Prepared::new(sample).unwrap();
            let mut accepted = Vec::new();
            for step in 0..4 {
                let point = prepared.recognize_next(&accepted).unwrap_or_else(|e| {
                    panic!("sample {si} step {step} accepted {accepted:?}: {e:?}")
                });
                accepted.push(point);
            }
            assert_eq!(accepted, batch);
        }
    }
    #[test]
    fn segments_glyphs_with_internal_gaps() {
        let mut img = image::GrayImage::from_pixel(250, 80, Luma([255]));
        for (x, y, w, h) in [
            (83, 2, 9, 12),
            (95, 2, 4, 12),
            (101, 2, 2, 12),
            (107, 2, 9, 12),
            (119, 2, 9, 12),
            (10, 30, 10, 24),
            (25, 30, 6, 24),
            (70, 31, 22, 24),
            (128, 31, 22, 24),
            (186, 31, 12, 24),
            (200, 31, 3, 24),
            (205, 31, 2, 24),
        ] {
            for xx in x..x + w {
                for yy in y..y + h {
                    img.put_pixel(xx, yy, Luma([0]));
                }
            }
        }
        let (targets, boxes) = segmentation(&DynamicImage::ImageLuma8(img)).unwrap();
        assert_eq!(targets.len(), 4);
        assert_eq!(targets[1].w, 8);
        assert_eq!(boxes.len(), 4);
        assert_eq!(boxes[3].w, 21);
    }
    #[test]
    fn probability_similarity_prefers_shared_alternatives() {
        let mut target = Glyph::new(BoxRect {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        });
        target.readings.push(Reading {
            text: "肓".into(),
            probability: 0.35,
            alternatives: vec![("肓".into(), 0.35), ("育".into(), 0.28), ("盲".into(), 0.1)],
        });
        let mut close = Glyph::new(BoxRect {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        });
        close.readings.push(Reading {
            text: "育".into(),
            probability: 0.99,
            alternatives: vec![("育".into(), 0.99), ("盲".into(), 0.005)],
        });
        let mut far = Glyph::new(BoxRect {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        });
        far.readings.push(Reading {
            text: "教".into(),
            probability: 0.99,
            alternatives: vec![("教".into(), 0.99), ("数".into(), 0.005)],
        });
        assert!(probability_similarity(&target, &close) > SIMILARITY_PAIR_FLOOR);
        assert!(
            probability_similarity(&target, &close)
                > probability_similarity(&target, &far) + SIMILARITY_MARGIN
        );
        let prepared = Prepared {
            image: DynamicImage::ImageLuma8(GrayImage::new(1, 1)),
            targets: vec![target],
            boxes: vec![far, close],
        };
        assert_eq!(prepared.similarity_solution(0, &[0, 1]), Some(vec![1]));
    }
    #[test]
    fn global_assignment_handles_extra_candidate_boxes() {
        let glyph = |text: &str| {
            let mut glyph = Glyph::new(BoxRect {
                x: 0,
                y: 0,
                w: 10,
                h: 10,
            });
            glyph.readings.push(Reading {
                text: text.into(),
                probability: 0.95,
                alternatives: vec![(text.into(), 0.95)],
            });
            glyph
        };
        let prepared = Prepared {
            image: DynamicImage::ImageLuma8(GrayImage::new(1, 1)),
            targets: vec![glyph("中"), glyph("国"), glyph("人"), glyph("民")],
            boxes: vec![
                glyph("天"),
                glyph("人"),
                glyph("中"),
                glyph("地"),
                glyph("民"),
                glyph("国"),
            ],
        };
        assert_eq!(
            prepared.exact_solution(0, &[0, 1, 2, 3, 4, 5]),
            Some(vec![2, 5, 1, 4])
        );
    }
    #[test]
    fn unique_matching_rejects_ambiguous_candidates() {
        let glyph = |text: &str| {
            let mut glyph = Glyph::new(BoxRect {
                x: 0,
                y: 0,
                w: 10,
                h: 10,
            });
            glyph.readings.push(Reading {
                text: text.into(),
                probability: 0.9,
                alternatives: vec![(text.into(), 0.9)],
            });
            glyph
        };
        let targets = [glyph("甲"), glyph("乙")];
        let boxes = [glyph("乙"), glyph("甲")];
        let exact = |targets: &[&Glyph], boxes: &[&Glyph]| {
            let mut solutions = Vec::new();
            let mut used = vec![false; boxes.len()];
            let mut chosen = Vec::new();
            let box_ids: Vec<usize> = (0..boxes.len()).collect();
            exact_search(
                targets,
                boxes,
                &box_ids,
                &mut used,
                &mut chosen,
                0.0,
                0,
                &mut solutions,
            );
            accept_solution(solutions, EXACT_MARGIN)
        };
        assert_eq!(
            exact(&[&targets[0], &targets[1]], &[&boxes[0], &boxes[1]]),
            Some(vec![1, 0])
        );
        let boxes = [glyph("甲"), glyph("甲"), glyph("乙")];
        assert_eq!(
            exact(
                &[&targets[0], &targets[1]],
                &[&boxes[0], &boxes[1], &boxes[2]]
            ),
            None
        );
    }
    #[test]
    fn target_crop_ignores_border_and_prompt() {
        let mut img = image::GrayImage::from_pixel(250, 80, Luma([255]));
        for x in 0..250 {
            img.put_pixel(x, 0, Luma([0]));
        }
        for (x, y, w, h) in [
            (5, 2, 60, 12),
            (84, 3, 8, 10),
            (96, 3, 8, 10),
            (108, 3, 8, 10),
            (120, 3, 8, 10),
            (10, 30, 16, 25),
            (65, 35, 16, 25),
            (120, 30, 16, 25),
            (190, 35, 16, 25),
        ] {
            for xx in x..x + w {
                for yy in y..y + h {
                    img.put_pixel(xx, yy, Luma([0]));
                }
            }
        }
        let (targets, boxes) = segmentation(&DynamicImage::ImageLuma8(img)).unwrap();
        assert_eq!(targets.len(), 4);
        assert_eq!(boxes.len(), 4);
        assert_eq!(targets[0].x, 84);
    }
    #[test]
    fn trailing_single_pixel_column_is_not_a_glyph() {
        let mut img = image::GrayImage::from_pixel(250, 80, Luma([255]));
        for (x, y, w, h) in [
            (84, 3, 8, 10),
            (96, 3, 8, 10),
            (108, 3, 8, 10),
            (120, 3, 8, 10),
            (10, 30, 16, 25),
            (65, 35, 16, 25),
            (120, 30, 16, 25),
            (190, 35, 16, 25),
            (248, 30, 2, 25),
        ] {
            for xx in x..x + w {
                for yy in y..y + h {
                    img.put_pixel(xx, yy, Luma([0]));
                }
            }
        }
        img.put_pixel(249, 40, Luma([0]));
        let (_, boxes) = segmentation(&DynamicImage::ImageLuma8(img)).unwrap();
        assert_eq!(boxes.len(), 4);
    }
}
pub fn coordinates(points: &[[u32; 2]]) -> Result<String, String> {
    if points.len() != 4
        || points.iter().any(|p| p[0] >= 250 || p[1] >= 80)
        || points
            .iter()
            .enumerate()
            .any(|(i, p)| points[..i].contains(p))
    {
        return Err("请依次点选四个不同的字".into());
    }
    Ok(points
        .iter()
        .map(|p| format!("{}-{}", p[0], p[1]))
        .collect::<Vec<_>>()
        .join(","))
}
