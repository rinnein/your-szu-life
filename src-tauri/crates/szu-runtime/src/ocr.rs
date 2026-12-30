use crate::local_model::{LocalModelStatus, LocalModelStore, Manifest};
use ddddocr_core::{
    traits::{Loader, OcrEngine},
    ModelMetadata, Normalization, Ocr, OcrResult, Resize,
};
use ddddocr_tract2::{loader::ModelLoader, OcrRuntime};
use image::{DynamicImage, GrayImage};
use std::{
    fs,
    sync::{Arc, Mutex, OnceLock},
};
use tauri::Emitter;

const MANIFEST: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/ocr/ddddocr/model.json"
));
const MAX_IMAGE_BYTES: usize = 1024 * 1024;
const TOP_ALTERNATIVES: usize = 6;

pub type OcrModelStatus = LocalModelStatus;

#[derive(Clone, Debug, PartialEq)]
pub struct OcrAlternative {
    pub text: String,
    pub probability: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrChar {
    pub text: String,
    pub probability: f32,
    pub alternatives: Vec<OcrAlternative>,
}

#[derive(Clone, Debug)]
pub struct OcrReading {
    pub text: String,
    pub confidence: f64,
    pub chars: Vec<OcrChar>,
}

impl OcrReading {
    pub fn char_confidence(&self) -> f32 {
        if self.chars.is_empty() {
            return 0.0;
        }
        self.chars.iter().map(|c| c.probability).sum::<f32>() / self.chars.len() as f32
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

pub struct OcrService {
    pub model: Arc<LocalModelStore>,
    pub engine: Mutex<Option<OcrRuntime>>,
}

static STORE: OnceLock<Arc<OcrService>> = OnceLock::new();

pub mod commands;

pub fn initialize(app: &tauri::AppHandle) -> Result<(), String> {
    let manifest = Manifest::load(MANIFEST, "OCR")?;
    let cache = szu_core::app_paths::local_model_dir(app)?
        .join("ocr")
        .join("ddddocr");
    fs::create_dir_all(&cache).map_err(|e| format!("无法创建 OCR 模型目录：{e}"))?;
    let model = Arc::new(LocalModelStore::new(
        manifest,
        cache,
        "OCR",
        "ocr-model-download-progress",
        "ocr-model-status-changed",
    ));
    model.set_status("checking", None, None);
    let service = Arc::new(OcrService {
        model: model.clone(),
        engine: Mutex::new(None),
    });
    STORE
        .set(service)
        .map_err(|_| "OCR 模型服务重复初始化".to_owned())?;
    let app = app.clone();
    std::thread::Builder::new()
        .name("ocr-model-startup".into())
        .spawn(move || {
            model.refresh_from_disk();
            if let Ok(status) = status() {
                let _ = app.emit("ocr-model-status-changed", status);
            }
        })
        .map_err(|e| format!("无法启动 OCR 模型检查：{e}"))?;
    Ok(())
}

fn store() -> Result<Arc<OcrService>, String> {
    if let Some(store) = STORE.get() {
        return Ok(store.clone());
    }
    // `testing` 由兄弟 crate 的 dev-dependencies 打开：依赖 crate 不会被
    // 编译成 `cfg(test)`，但兄弟 crate 的测试需要这里能自建临时模型缓存。
    #[cfg(any(test, feature = "testing"))]
    {
        let manifest = Manifest::load(MANIFEST, "OCR")?;
        let cache = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/model-cache/ocr/ddddocr");
        let model = Arc::new(LocalModelStore::new(
            manifest,
            cache,
            "OCR",
            "ocr-model-download-progress",
            "ocr-model-status-changed",
        ));
        model.refresh_from_disk();
        let service = Arc::new(OcrService {
            model,
            engine: Mutex::new(None),
        });
        let _ = STORE.set(service.clone());
        return STORE
            .get()
            .cloned()
            .ok_or_else(|| "OCR 模型服务尚未初始化".into());
    }
    #[cfg(not(any(test, feature = "testing")))]
    Err("OCR 模型服务尚未初始化".into())
}

pub fn status() -> Result<OcrModelStatus, String> {
    let service = store()?;
    Ok(service.model.status())
}

pub async fn download_command(
    app: tauri::AppHandle,
    channel: Option<tauri::ipc::Channel<crate::local_model::ModelDownloadChannelEvent>>,
    force: bool,
) -> Result<OcrModelStatus, String> {
    let service = store()?;
    if force {
        let mut engine = service.engine.lock().map_err(|_| "验证码识别器不可用")?;
        *engine = None;
    }
    service
        .model
        .clone()
        .download_command(app, channel, force)
        .await
}

fn with_engine<T>(run: impl FnOnce(&OcrRuntime) -> Result<T, String>) -> Result<T, String> {
    let service = store()?;
    let mut engine = service.engine.lock().map_err(|_| "验证码识别器不可用")?;
    if engine.is_none() {
        let model = service.model.bytes()?;
        let session = ModelLoader::default()
            .build_from_bytes(&model)
            .map_err(|_| "ocr_model_invalid")?;
        *engine = Some(OcrRuntime::new(
            session,
            ModelMetadata::from_builtin_beta(
                false,
                Resize::DynamicWidth(64),
                1,
                Normalization::MinusOneToOne,
            ),
        ));
    }
    run(engine.as_ref().unwrap())
}

fn top_alternatives(row: &[f32], charset: &ddddocr_core::Charset) -> Vec<OcrAlternative> {
    let mut top: Vec<(usize, f32)> = Vec::with_capacity(TOP_ALTERNATIVES);
    for (index, &probability) in row.iter().enumerate().skip(1) {
        if top.len() < TOP_ALTERNATIVES {
            top.push((index, probability));
            top.sort_by(|a, b| b.1.total_cmp(&a.1));
        } else if probability > top[TOP_ALTERNATIVES - 1].1 {
            top[TOP_ALTERNATIVES - 1] = (index, probability);
            top.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
    }
    top.into_iter()
        .filter_map(|(index, probability)| {
            let text = charset.index_to_char_ref(index)?;
            (!text.is_empty()).then(|| OcrAlternative {
                text: text.to_owned(),
                probability,
            })
        })
        .collect()
}

fn decode_reading(
    runtime: &OcrRuntime,
    text: String,
    probabilities: Vec<Vec<f32>>,
    confidence: f64,
) -> OcrReading {
    let charset = &runtime.metadata().charset;
    let mut chars = Vec::new();
    let mut previous = -1_i64;
    for row in &probabilities {
        let Some((index, probability)) = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
        else {
            continue;
        };
        let index = index as i64;
        if index == previous {
            continue;
        }
        previous = index;
        if index == 0 {
            continue;
        }
        let Some(token) = charset.index_to_char_ref(index as usize) else {
            continue;
        };
        if token.is_empty() {
            continue;
        }
        chars.push(OcrChar {
            text: token.to_owned(),
            probability: *probability,
            alternatives: top_alternatives(row, charset),
        });
    }
    let decoded = chars.iter().map(|c| c.text.as_str()).collect::<String>();
    OcrReading {
        text: if text.is_empty() { decoded } else { text },
        confidence,
        chars,
    }
}

pub fn recognize_reading(image: &DynamicImage) -> Result<OcrReading, String> {
    let height = u64::from(image.height().max(1));
    let scaled_width = u64::from(image.width()).saturating_mul(64) / height;
    let probability = scaled_width <= 1024;
    with_engine(|engine| {
        let result = Ocr::builder()
            .probability(probability)
            .build_with(engine)
            .predict(image)
            .map_err(|_| "captcha_recognition_failed".to_owned())?;
        Ok(match result {
            OcrResult::Text(text) => OcrReading {
                text,
                confidence: 1.0,
                chars: Vec::new(),
            },
            OcrResult::Probability {
                text,
                probabilities,
                confidence,
            } => decode_reading(engine, text, probabilities, confidence),
            OcrResult::Unsupported { .. } => OcrReading {
                text: String::new(),
                confidence: 0.0,
                chars: Vec::new(),
            },
        })
    })
}

fn otsu_level(gray: &GrayImage) -> u8 {
    let mut histogram = [0u32; 256];
    for pixel in gray.pixels() {
        histogram[pixel[0] as usize] += 1;
    }
    let total = u64::from(gray.width()) * u64::from(gray.height());
    let sum: f64 = histogram
        .iter()
        .enumerate()
        .map(|(level, count)| level as f64 * f64::from(*count))
        .sum();
    let mut background_weight = 0.0_f64;
    let mut background_sum = 0.0_f64;
    let mut best_variance = -1.0_f64;
    let mut threshold = 128_u8;
    for (level, &count) in histogram.iter().enumerate() {
        background_weight += f64::from(count);
        if background_weight <= 0.0 {
            continue;
        }
        let foreground_weight = total as f64 - background_weight;
        if foreground_weight <= 0.0 {
            break;
        }
        background_sum += level as f64 * f64::from(count);
        let background_mean = background_sum / background_weight;
        let foreground_mean = (sum - background_sum) / foreground_weight;
        let variance = background_weight
            * foreground_weight
            * (background_mean - foreground_mean)
            * (background_mean - foreground_mean);
        if variance > best_variance {
            best_variance = variance;
            threshold = level as u8;
        }
    }
    threshold
}

fn binary_variant(image: &DynamicImage, invert: bool) -> DynamicImage {
    let gray = image.to_luma8();
    let level = otsu_level(&gray);
    let mut out = GrayImage::new(gray.width(), gray.height());
    for (x, y, pixel) in gray.enumerate_pixels() {
        let dark = pixel[0] <= level;
        out.put_pixel(x, y, image::Luma([if dark ^ invert { 0 } else { 255 }]));
    }
    DynamicImage::ImageLuma8(out)
}

fn fallback_variants(image: &DynamicImage) -> Vec<DynamicImage> {
    let mut variants = vec![binary_variant(image, false), binary_variant(image, true)];
    if image.width() <= 1024 && image.height() <= 1024 {
        let upscaled = image.resize_exact(
            image.width() * 2,
            image.height() * 2,
            image::imageops::FilterType::CatmullRom,
        );
        variants.push(binary_variant(&upscaled, false));
        variants.push(upscaled);
    }
    variants
}

fn confident(reading: &OcrReading) -> bool {
    if reading.is_empty() {
        return false;
    }
    if reading.chars.is_empty() {
        return true;
    }
    reading.char_confidence() >= 0.55
        && reading
            .chars
            .iter()
            .all(|character| character.probability >= 0.30)
}

fn best_reading(readings: Vec<OcrReading>) -> OcrReading {
    let mut groups: Vec<(String, f64, OcrReading)> = Vec::new();
    for reading in readings {
        let text: String = reading
            .text
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        if text.is_empty() {
            continue;
        }
        let weight = f64::from(reading.char_confidence()) + 0.01 * text.chars().count() as f64;
        if let Some(group) = groups.iter_mut().find(|(value, _, _)| value == &text) {
            group.1 += weight;
            if f64::from(reading.char_confidence()) > f64::from(group.2.char_confidence()) {
                group.2 = reading;
            }
        } else {
            groups.push((text, weight, reading));
        }
    }
    groups
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(_, _, mut reading)| {
            reading.text = reading
                .text
                .chars()
                .filter(|character| !character.is_whitespace())
                .collect();
            reading
        })
        .unwrap_or(OcrReading {
            text: String::new(),
            confidence: 0.0,
            chars: Vec::new(),
        })
}

pub fn recognize_image(image: &DynamicImage) -> Result<String, String> {
    let first = recognize_reading(image)?;
    if confident(&first) {
        return Ok(first.text);
    }
    let mut readings = vec![first];
    for variant in fallback_variants(image) {
        if let Ok(reading) = recognize_reading(&variant) {
            readings.push(reading);
        }
    }
    Ok(best_reading(readings).text)
}

pub fn recognize(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("验证码图片过大".into());
    }
    let image = image::load_from_memory(bytes).map_err(|_| "验证码图片无效")?;
    if image.width() > 2048 || image.height() > 2048 {
        return Err("验证码尺寸无效".into());
    }
    recognize_image(&image)
}
