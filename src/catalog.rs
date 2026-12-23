//! 精选模型目录：常用开源对话 / 编程 / 视觉 / 嵌入模型的 GGUF 仓库，按本机内存给出推荐。
//! 只记录仓库和推荐的量化档位；具体文件、大小和 SHA-256 在下载时从 Hugging Face 实时读取。

use serde::Serialize;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub id: &'static str,
    pub name: &'static str,
    pub family: &'static str,
    pub repo: &'static str,
    /// 推荐下载的量化档位（文件名里包含的片段）
    pub quant: &'static str,
    /// 参数量（十亿），MoE 写总参数
    pub params_b: f32,
    /// 推荐量化下的大致文件大小（GB）
    pub size_gb: f32,
    /// 能跑起来的大致内存 / 显存需求（GB，含 8K 上下文）
    pub min_mem_gb: f32,
    pub tags: &'static [&'static str],
    /// 仓库里有 mmproj（看图）文件
    pub vision: bool,
    pub desc: &'static str,
}

macro_rules! m {
    ($id:expr, $name:expr, $family:expr, $repo:expr, $quant:expr, $p:expr, $size:expr, $mem:expr, $tags:expr, $vision:expr, $desc:expr) => {
        CatalogModel { id: $id, name: $name, family: $family, repo: $repo, quant: $quant, params_b: $p, size_gb: $size, min_mem_gb: $mem, tags: $tags, vision: $vision, desc: $desc }
    };
}

pub fn catalog() -> Vec<CatalogModel> {
    vec![
        m!("qwen3.5-0.8b", "Qwen3.5 0.8B", "Qwen", "unsloth/Qwen3.5-0.8B-GGUF", "Q4_K_M", 0.8, 0.6, 2.0, &["chat", "small"], true, "极小的通义千问，老电脑和纯 CPU 也能流畅对话，适合试用和简单问答。"),
        m!("qwen3.5-2b", "Qwen3.5 2B", "Qwen", "unsloth/Qwen3.5-2B-GGUF", "Q4_K_M", 2.0, 1.3, 3.0, &["chat", "small", "vision"], true, "体积小、中文好，能看图；8 GB 内存的电脑首选。"),
        m!("qwen3.5-4b", "Qwen3.5 4B", "Qwen", "unsloth/Qwen3.5-4B-GGUF", "Q4_K_M", 4.0, 2.7, 5.0, &["chat", "vision", "tools"], true, "日常对话、写作、工具调用的均衡选择，支持看图。"),
        m!("qwen3.5-9b", "Qwen3.5 9B", "Qwen", "unsloth/Qwen3.5-9B-GGUF", "Q4_K_M", 9.0, 5.7, 8.0, &["chat", "vision", "tools", "agent"], true, "8 GB 显卡上的主力模型：中文、推理、Agent 都不错。"),
        m!("qwen3.6-27b", "Qwen3.6 27B", "Qwen", "unsloth/Qwen3.6-27B-GGUF", "Q4_K_M", 27.0, 16.5, 20.0, &["chat", "vision", "tools", "agent", "reasoning"], true, "稠密大模型，质量明显更高，适合 24 GB 显卡。"),
        m!("qwen3.6-35b-a3b", "Qwen3.6 35B-A3B", "Qwen", "unsloth/Qwen3.6-35B-A3B-GGUF", "Q4_K_M", 35.0, 21.0, 24.0, &["chat", "vision", "tools", "agent", "moe"], true, "MoE 模型，每次只激活约 3B 参数，显存不够时放内存也比较快。"),
        m!("qwen3.5-122b-a10b", "Qwen3.5 122B-A10B", "Qwen", "unsloth/Qwen3.5-122B-A10B-GGUF", "Q4_K_M", 122.0, 72.0, 80.0, &["chat", "vision", "agent", "moe", "large"], true, "大型 MoE，需要 64 GB 以上内存 + 显卡分层。"),
        m!("gemma-4-e2b", "Gemma 4 E2B", "Gemma", "unsloth/gemma-4-E2B-it-GGUF", "Q4_K_M", 5.0, 3.0, 4.0, &["chat", "small", "vision"], true, "Google 面向端侧的小模型，多语言，能看图。"),
        m!("gemma-4-e4b", "Gemma 4 E4B", "Gemma", "unsloth/gemma-4-E4B-it-GGUF", "Q4_K_M", 8.0, 4.6, 6.0, &["chat", "vision"], true, "端侧 Gemma 的大号，质量和速度平衡。"),
        m!("gemma-4-12b", "Gemma 4 12B", "Gemma", "unsloth/gemma-4-12b-it-GGUF", "Q4_K_M", 12.0, 7.3, 10.0, &["chat", "vision", "writing"], true, "写作和翻译出色，12 GB 显卡合适。"),
        m!("gemma-4-26b-a4b", "Gemma 4 26B-A4B", "Gemma", "unsloth/gemma-4-26B-A4B-it-GGUF", "Q4_K_M", 26.0, 16.0, 18.0, &["chat", "vision", "moe"], true, "Gemma 的 MoE 版，激活参数少，速度快。"),
        m!("gemma-4-31b", "Gemma 4 31B", "Gemma", "unsloth/gemma-4-31B-it-GGUF", "Q4_K_M", 31.0, 18.5, 22.0, &["chat", "vision", "writing", "large"], true, "Gemma 4 稠密旗舰，24 GB 显卡可跑 Q4。"),
        m!("gpt-oss-20b", "gpt-oss 20B", "OpenAI", "unsloth/gpt-oss-20b-GGUF", "Q4_K_M", 21.0, 11.6, 14.0, &["chat", "reasoning", "tools", "moe"], false, "OpenAI 的开放权重 MoE，推理和工具调用强，16 GB 内存即可。"),
        m!("gpt-oss-120b", "gpt-oss 120B", "OpenAI", "unsloth/gpt-oss-120b-GGUF", "Q4_K_M", 117.0, 63.0, 72.0, &["chat", "reasoning", "tools", "moe", "large"], false, "大号 gpt-oss，需要大内存工作站。"),
        m!("glm-4.7-flash", "GLM-4.7 Flash", "GLM", "unsloth/GLM-4.7-Flash-GGUF", "Q4_K_M", 30.0, 18.0, 22.0, &["chat", "agent", "code", "moe"], false, "智谱的轻量 MoE，中文与 Agent 任务表现好。"),
        m!("devstral-small-2", "Devstral Small 2 24B", "Mistral", "unsloth/Devstral-Small-2-24B-Instruct-2512-GGUF", "Q4_K_M", 24.0, 14.3, 18.0, &["code", "agent", "vision"], true, "Mistral 的编程 Agent 模型，适合在 Agent 页改代码。"),
        m!("qwen3-coder-30b-a3b", "Qwen3 Coder 30B-A3B", "Qwen", "unsloth/Qwen3-Coder-30B-A3B-Instruct-GGUF", "Q4_K_M", 30.0, 18.6, 22.0, &["code", "agent", "moe"], false, "编程专用 MoE，写代码、改代码、跑命令。"),
        m!("llama-3.1-8b", "Llama 3.1 8B", "Llama", "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF", "Q4_K_M", 8.0, 4.9, 7.0, &["chat"], false, "Meta 的经典 8B 模型，英文对话稳定。"),
        m!("deepseek-r1-qwen3-8b", "DeepSeek-R1 0528 Qwen3 8B", "DeepSeek", "unsloth/DeepSeek-R1-0528-Qwen3-8B-GGUF", "Q4_K_M", 8.0, 5.0, 7.0, &["reasoning", "chat"], false, "DeepSeek R1 蒸馏版，会先思考再回答，适合数学和逻辑题。"),
        m!("phi-4", "Phi-4 14B", "Phi", "microsoft/phi-4-gguf", "Q4_K", 14.7, 9.0, 11.0, &["chat", "reasoning"], false, "微软 Phi-4，英文推理与数学表现好。"),
        m!("qwen3-embedding-0.6b", "Qwen3 Embedding 0.6B", "Qwen", "Qwen/Qwen3-Embedding-0.6B-GGUF", "Q8_0", 0.6, 0.64, 1.5, &["embedding"], false, "知识库用的嵌入模型，中英文检索效果好、速度快。"),
        m!("nomic-embed-v1.5", "nomic-embed-text v1.5", "Nomic", "nomic-ai/nomic-embed-text-v1.5-GGUF", "Q8_0", 0.14, 0.15, 0.6, &["embedding"], false, "很小的英文嵌入模型，CPU 上也很快。"),
    ]
}

/// 按可用内存（显存 + 内存里能给模型用的部分）推荐：能跑的里面挑参数最多的几个。
pub fn recommend(mem_gb: f32, tag: Option<&str>) -> Vec<CatalogModel> {
    let mut fit: Vec<CatalogModel> = catalog()
        .into_iter()
        .filter(|m| m.min_mem_gb <= mem_gb && !m.tags.contains(&"embedding"))
        .filter(|m| tag.map(|t| m.tags.contains(&t)).unwrap_or(true))
        .collect();
    fit.sort_by(|a, b| b.params_b.partial_cmp(&a.params_b).unwrap_or(std::cmp::Ordering::Equal));
    fit.truncate(6);
    fit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_entries_are_well_formed() {
        let all = catalog();
        let mut ids: Vec<_> = all.iter().map(|m| m.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "ids must be unique");
        for m in &all {
            assert!(m.repo.contains('/') && m.repo.to_ascii_lowercase().contains("gguf"), "{}", m.repo);
            assert!(m.min_mem_gb >= m.size_gb, "{}", m.id);
            assert!(!m.desc.is_empty());
        }
        assert!(all.iter().any(|m| m.tags.contains(&"embedding")));
    }

    #[test]
    fn recommendation_respects_memory() {
        let small = recommend(4.0, None);
        assert!(!small.is_empty() && small.iter().all(|m| m.min_mem_gb <= 4.0));
        let big = recommend(24.0, Some("code"));
        assert!(big.iter().all(|m| m.tags.contains(&"code")));
        assert!(big.len() >= 2);
        assert!(recommend(0.5, None).is_empty());
    }
}
