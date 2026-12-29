use crate::models::{LocalModelFamily, LocalQuant};

#[derive(Debug, Clone)]
pub struct HardwareInfo {
    pub gpu_name: String,
    pub vram_gb: f64,
    pub total_ram_gb: f64,
    #[allow(dead_code)]
    pub avail_ram_gb: f64,
    pub has_dedicated_gpu: bool,
}

impl Default for HardwareInfo {
    fn default() -> Self {
        Self {
            gpu_name: "Unknown".to_string(),
            vram_gb: 0.0,
            total_ram_gb: 16.0,
            avail_ram_gb: 8.0,
            has_dedicated_gpu: false,
        }
    }
}

impl HardwareInfo {
    pub fn summary_line(&self) -> String {
        let gpu = if self.gpu_name.trim().is_empty() {
            "GPU 미감지"
        } else {
            self.gpu_name.trim()
        };
        format!(
            "{gpu} · VRAM {:.1} GB · RAM {:.1} GB",
            self.vram_gb, self.total_ram_gb
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LocalModelArtifact {
    pub family: LocalModelFamily,
    pub quant: LocalQuant,
    pub display_name: &'static str,
    pub quant_label: &'static str,
    pub hf_repo: &'static str,
    pub file_name: &'static str,
    pub mmproj_hf_file: Option<&'static str>,
    pub mmproj_local_name: Option<&'static str>,
    pub approx_size_gb: f64,
    pub gpu_req_vram_gb: f64,
    pub is_moe: bool,
}

impl LocalModelArtifact {
    pub fn download_url(&self) -> String {
        format!(
            "https://huggingface.co/{}/resolve/main/{}",
            self.hf_repo, self.file_name
        )
    }

    pub fn mmproj_download_url(&self) -> Option<String> {
        self.mmproj_hf_file.map(|f| {
            format!("https://huggingface.co/{}/resolve/main/{}", self.hf_repo, f)
        })
    }

    pub fn full_label(&self) -> String {
        format!("{} {}", self.display_name, self.quant_label)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFit {
    RecommendedGpu,
    RecommendedHybrid,
    FitsGpu,
    FitsHybrid,
    CpuOnly,
    Insufficient,
}

impl ModelFit {
    pub fn label(self) -> &'static str {
        match self {
            ModelFit::RecommendedGpu => "추천 · GPU",
            ModelFit::RecommendedHybrid => "추천 · 하이브리드",
            ModelFit::FitsGpu => "GPU",
            ModelFit::FitsHybrid => "하이브리드",
            ModelFit::CpuOnly => "RAM",
            ModelFit::Insufficient => "메모리 부족",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalRecommendation {
    pub family: LocalModelFamily,
    pub quant: LocalQuant,
    pub run_mode: &'static str,
}

pub const PRESET_FAMILIES: [LocalModelFamily; 5] = [
    LocalModelFamily::Gemma4E4B,
    LocalModelFamily::Gemma4_12B,
    LocalModelFamily::Gemma4_26B,
    LocalModelFamily::Gemma4_31B,
    LocalModelFamily::TranslateGemma4SubE4B,
];

pub const LOCAL_MODEL_CATALOG: [LocalModelArtifact; 9] = [
    LocalModelArtifact {
        family: LocalModelFamily::Gemma4E4B,
        quant: LocalQuant::UdQ4KXl,
        display_name: "Gemma 4 E4B",
        quant_label: "UD-Q4_K_XL",
        hf_repo: "unsloth/gemma-4-E4B-it-GGUF",
        file_name: "gemma-4-E4B-it-UD-Q4_K_XL.gguf",
        mmproj_hf_file: Some("mmproj-BF16.gguf"),
        mmproj_local_name: Some("mmproj-gemma-4-E4B-it-BF16.gguf"),
        approx_size_gb: 4.77,
        gpu_req_vram_gb: 5.5,
        is_moe: false,
    },
    LocalModelArtifact {
        family: LocalModelFamily::Gemma4E4B,
        quant: LocalQuant::UdQ5KXl,
        display_name: "Gemma 4 E4B",
        quant_label: "UD-Q5_K_XL",
        hf_repo: "unsloth/gemma-4-E4B-it-GGUF",
        file_name: "gemma-4-E4B-it-UD-Q5_K_XL.gguf",
        mmproj_hf_file: Some("mmproj-BF16.gguf"),
        mmproj_local_name: Some("mmproj-gemma-4-E4B-it-BF16.gguf"),
        approx_size_gb: 6.20,
        gpu_req_vram_gb: 7.0,
        is_moe: false,
    },
    LocalModelArtifact {
        family: LocalModelFamily::Gemma4_12B,
        quant: LocalQuant::UdQ4KXl,
        display_name: "Gemma 4 12B",
        quant_label: "UD-Q4_K_XL",
        hf_repo: "unsloth/gemma-4-12b-it-GGUF",
        file_name: "gemma-4-12b-it-UD-Q4_K_XL.gguf",
        mmproj_hf_file: Some("mmproj-BF16.gguf"),
        mmproj_local_name: Some("mmproj-gemma-4-12b-it-BF16.gguf"),
        approx_size_gb: 6.86,
        gpu_req_vram_gb: 7.5,
        is_moe: false,
    },
    LocalModelArtifact {
        family: LocalModelFamily::Gemma4_12B,
        quant: LocalQuant::UdQ5KXl,
        display_name: "Gemma 4 12B",
        quant_label: "UD-Q5_K_XL",
        hf_repo: "unsloth/gemma-4-12b-it-GGUF",
        file_name: "gemma-4-12b-it-UD-Q5_K_XL.gguf",
        mmproj_hf_file: Some("mmproj-BF16.gguf"),
        mmproj_local_name: Some("mmproj-gemma-4-12b-it-BF16.gguf"),
        approx_size_gb: 8.01,
        gpu_req_vram_gb: 9.5,
        is_moe: false,
    },
    LocalModelArtifact {
        family: LocalModelFamily::Gemma4_26B,
        quant: LocalQuant::UdQ4KXl,
        display_name: "Gemma 4 26B-A4B",
        quant_label: "UD-Q4_K_XL",
        hf_repo: "unsloth/gemma-4-26B-A4B-it-GGUF",
        file_name: "gemma-4-26B-A4B-it-UD-Q4_K_XL.gguf",
        mmproj_hf_file: Some("mmproj-BF16.gguf"),
        mmproj_local_name: Some("mmproj-gemma-4-26B-A4B-it-BF16.gguf"),
        approx_size_gb: 15.84,
        gpu_req_vram_gb: 17.5,
        is_moe: true,
    },
    LocalModelArtifact {
        family: LocalModelFamily::Gemma4_26B,
        quant: LocalQuant::UdQ5KXl,
        display_name: "Gemma 4 26B-A4B",
        quant_label: "UD-Q5_K_XL",
        hf_repo: "unsloth/gemma-4-26B-A4B-it-GGUF",
        file_name: "gemma-4-26B-A4B-it-UD-Q5_K_XL.gguf",
        mmproj_hf_file: Some("mmproj-BF16.gguf"),
        mmproj_local_name: Some("mmproj-gemma-4-26B-A4B-it-BF16.gguf"),
        approx_size_gb: 19.76,
        gpu_req_vram_gb: 21.5,
        is_moe: true,
    },
    LocalModelArtifact {
        family: LocalModelFamily::Gemma4_31B,
        quant: LocalQuant::UdQ4KXl,
        display_name: "Gemma 4 31B",
        quant_label: "UD-Q4_K_XL",
        hf_repo: "unsloth/gemma-4-31B-it-GGUF",
        file_name: "gemma-4-31B-it-UD-Q4_K_XL.gguf",
        mmproj_hf_file: Some("mmproj-BF16.gguf"),
        mmproj_local_name: Some("mmproj-gemma-4-31B-it-BF16.gguf"),
        approx_size_gb: 17.53,
        gpu_req_vram_gb: 19.5,
        is_moe: false,
    },
    LocalModelArtifact {
        family: LocalModelFamily::Gemma4_31B,
        quant: LocalQuant::UdQ5KXl,
        display_name: "Gemma 4 31B",
        quant_label: "UD-Q5_K_XL",
        hf_repo: "unsloth/gemma-4-31B-it-GGUF",
        file_name: "gemma-4-31B-it-UD-Q5_K_XL.gguf",
        mmproj_hf_file: Some("mmproj-BF16.gguf"),
        mmproj_local_name: Some("mmproj-gemma-4-31B-it-BF16.gguf"),
        approx_size_gb: 20.39,
        gpu_req_vram_gb: 23.0,
        is_moe: false,
    },
    LocalModelArtifact {
        family: LocalModelFamily::TranslateGemma4SubE4B,
        quant: LocalQuant::UdQ4KXl,
        display_name: "Translate Gemma 4 Sub E4B",
        quant_label: "Q4_K_XL",
        hf_repo: "17slever17/translate-gemma-4-sub-e4b-GGUF",
        file_name: "translate_gemma4_sub-E4B-Q4_K_XL.gguf",
        mmproj_hf_file: None,
        mmproj_local_name: None,
        approx_size_gb: 4.77,
        gpu_req_vram_gb: 5.5,
        is_moe: false,
    },
];

pub fn lookup_artifact(
    family: LocalModelFamily,
    quant: LocalQuant,
) -> Option<&'static LocalModelArtifact> {
    if family == LocalModelFamily::CustomGguf {
        return None;
    }
    let effective_quant = if family == LocalModelFamily::TranslateGemma4SubE4B {
        LocalQuant::UdQ4KXl
    } else {
        quant
    };
    LOCAL_MODEL_CATALOG
        .iter()
        .find(|a| a.family == family && a.quant == effective_quant)
}

pub fn recommend_local_model(hw: &HardwareInfo) -> LocalRecommendation {
    if hw.vram_gb >= 23.0 {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4_31B,
            quant: LocalQuant::UdQ5KXl,
            run_mode: "GPU",
        }
    } else if hw.vram_gb >= 19.5 {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4_31B,
            quant: LocalQuant::UdQ4KXl,
            run_mode: "GPU",
        }
    } else if hw.vram_gb >= 17.5 {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4_26B,
            quant: LocalQuant::UdQ4KXl,
            run_mode: "GPU",
        }
    } else if hw.vram_gb >= 11.5 && hw.total_ram_gb >= 28.0 {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4_26B,
            quant: LocalQuant::UdQ4KXl,
            run_mode: "하이브리드",
        }
    } else if hw.vram_gb >= 9.5 {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4_12B,
            quant: LocalQuant::UdQ5KXl,
            run_mode: "GPU",
        }
    } else if hw.vram_gb >= 7.5 {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4_12B,
            quant: LocalQuant::UdQ4KXl,
            run_mode: "GPU",
        }
    } else if hw.vram_gb >= 7.0 {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4E4B,
            quant: LocalQuant::UdQ5KXl,
            run_mode: "GPU",
        }
    } else if hw.vram_gb >= 5.5 {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4E4B,
            quant: LocalQuant::UdQ4KXl,
            run_mode: "GPU",
        }
    } else {
        LocalRecommendation {
            family: LocalModelFamily::Gemma4E4B,
            quant: LocalQuant::UdQ4KXl,
            run_mode: "RAM",
        }
    }
}

pub fn evaluate_model_fit(
    hw: &HardwareInfo,
    family: LocalModelFamily,
    quant: LocalQuant,
) -> ModelFit {
    let Some(art) = lookup_artifact(family, quant) else {
        return ModelFit::CpuOnly;
    };
    let rec = recommend_local_model(hw);
    let is_rec = rec.family == art.family && rec.quant == art.quant;

    if hw.vram_gb >= art.gpu_req_vram_gb {
        return if is_rec {
            ModelFit::RecommendedGpu
        } else {
            ModelFit::FitsGpu
        };
    }

    if art.is_moe && hw.vram_gb >= 6.0 && hw.total_ram_gb >= art.approx_size_gb + 6.0 {
        return if is_rec {
            ModelFit::RecommendedHybrid
        } else {
            ModelFit::FitsHybrid
        };
    }

    if hw.vram_gb >= 4.0 && hw.vram_gb + hw.total_ram_gb >= art.approx_size_gb + 8.0 {
        return if is_rec {
            ModelFit::RecommendedHybrid
        } else {
            ModelFit::FitsHybrid
        };
    }

    if hw.total_ram_gb >= art.approx_size_gb + 4.0 {
        return ModelFit::CpuOnly;
    }

    ModelFit::Insufficient
}

#[cfg(windows)]
pub fn detect_hardware() -> HardwareInfo {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let (total_ram_gb, avail_ram_gb) = unsafe {
        let mut mem = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut mem).is_ok() {
            let gb = 1024.0 * 1024.0 * 1024.0;
            (
                mem.ullTotalPhys as f64 / gb,
                mem.ullAvailPhys as f64 / gb,
            )
        } else {
            (16.0, 8.0)
        }
    };

    let mut best_name = String::new();
    let mut best_vram_bytes: u64 = 0;

    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut idx = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(idx) {
                idx += 1;
                let Ok(desc) = adapter.GetDesc1() else {
                    continue;
                };
                if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                    continue;
                }
                let vram = desc.DedicatedVideoMemory as u64;
                if vram > best_vram_bytes || (best_name.is_empty() && vram == best_vram_bytes) {
                    let end = desc
                        .Description
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(desc.Description.len());
                    let name = String::from_utf16_lossy(&desc.Description[..end])
                        .trim()
                        .to_string();
                    if !name.is_empty() {
                        best_name = name;
                        best_vram_bytes = vram;
                    }
                }
            }
        }
    }

    let vram_gb = best_vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let has_dedicated_gpu = vram_gb >= 2.0;

    HardwareInfo {
        gpu_name: if best_name.is_empty() {
            "GPU 미감지".to_string()
        } else {
            best_name
        },
        vram_gb,
        total_ram_gb,
        avail_ram_gb,
        has_dedicated_gpu,
    }
}

#[cfg(not(windows))]
pub fn detect_hardware() -> HardwareInfo {
    HardwareInfo::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hw(vram_gb: f64, total_ram_gb: f64) -> HardwareInfo {
        HardwareInfo {
            gpu_name: "Test GPU".to_string(),
            vram_gb,
            total_ram_gb,
            avail_ram_gb: total_ram_gb * 0.6,
            has_dedicated_gpu: vram_gb >= 2.0,
        }
    }

    #[test]
    fn test_recommend_local_model_tiers() {
        let r0 = recommend_local_model(&hw(0.0, 16.0));
        assert_eq!((r0.family, r0.quant, r0.run_mode), (LocalModelFamily::Gemma4E4B, LocalQuant::UdQ4KXl, "RAM"));

        let r6 = recommend_local_model(&hw(6.0, 16.0));
        assert_eq!((r6.family, r6.quant, r6.run_mode), (LocalModelFamily::Gemma4E4B, LocalQuant::UdQ4KXl, "GPU"));

        let r78 = recommend_local_model(&hw(7.8, 31.2));
        assert_eq!((r78.family, r78.quant, r78.run_mode), (LocalModelFamily::Gemma4_12B, LocalQuant::UdQ4KXl, "GPU"));

        let r8 = recommend_local_model(&hw(8.0, 16.0));
        assert_eq!((r8.family, r8.quant, r8.run_mode), (LocalModelFamily::Gemma4_12B, LocalQuant::UdQ4KXl, "GPU"));

        let r10 = recommend_local_model(&hw(10.0, 16.0));
        assert_eq!((r10.family, r10.quant, r10.run_mode), (LocalModelFamily::Gemma4_12B, LocalQuant::UdQ5KXl, "GPU"));

        let r12_16 = recommend_local_model(&hw(12.0, 16.0));
        assert_eq!((r12_16.family, r12_16.quant, r12_16.run_mode), (LocalModelFamily::Gemma4_12B, LocalQuant::UdQ5KXl, "GPU"));

        let r12_32 = recommend_local_model(&hw(12.0, 32.0));
        assert_eq!((r12_32.family, r12_32.quant, r12_32.run_mode), (LocalModelFamily::Gemma4_26B, LocalQuant::UdQ4KXl, "하이브리드"));

        let r16_32 = recommend_local_model(&hw(16.0, 32.0));
        assert_eq!((r16_32.family, r16_32.quant, r16_32.run_mode), (LocalModelFamily::Gemma4_26B, LocalQuant::UdQ4KXl, "하이브리드"));

        let r18 = recommend_local_model(&hw(18.0, 32.0));
        assert_eq!((r18.family, r18.quant, r18.run_mode), (LocalModelFamily::Gemma4_26B, LocalQuant::UdQ4KXl, "GPU"));

        let r24 = recommend_local_model(&hw(24.0, 32.0));
        assert_eq!((r24.family, r24.quant, r24.run_mode), (LocalModelFamily::Gemma4_31B, LocalQuant::UdQ5KXl, "GPU"));

        let r32 = recommend_local_model(&hw(32.0, 64.0));
        assert_eq!((r32.family, r32.quant, r32.run_mode), (LocalModelFamily::Gemma4_31B, LocalQuant::UdQ5KXl, "GPU"));
    }

    #[test]
    fn test_evaluate_model_fit_labels() {
        let info = hw(12.0, 32.0);
        assert_eq!(
            evaluate_model_fit(&info, LocalModelFamily::Gemma4_26B, LocalQuant::UdQ4KXl),
            ModelFit::RecommendedHybrid
        );
        assert_eq!(
            evaluate_model_fit(&info, LocalModelFamily::Gemma4_12B, LocalQuant::UdQ5KXl),
            ModelFit::FitsGpu
        );
        assert_eq!(
            evaluate_model_fit(&hw(24.0, 32.0), LocalModelFamily::Gemma4_31B, LocalQuant::UdQ5KXl),
            ModelFit::RecommendedGpu
        );
    }

    #[test]
    fn test_catalog_excludes_q3_and_maps_translate_sub_e4b() {
        for art in LOCAL_MODEL_CATALOG {
            assert!(!art.file_name.contains("Q3"));
            assert!(!art.quant_label.contains("Q3"));
        }
        let sub = lookup_artifact(LocalModelFamily::TranslateGemma4SubE4B, LocalQuant::UdQ5KXl)
            .expect("translate sub e4b fallback");
        assert_eq!(sub.file_name, "translate_gemma4_sub-E4B-Q4_K_XL.gguf");
    }
}
