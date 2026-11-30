//! Простейшие настройки в текстовом файле `key=value` (без serde — меньше зависимостей).

use std::path::PathBuf;

pub struct Config {
    pub dark: bool,
    pub font_size: f32,
    /// Индекс акцентного градиента (theme::ACCENTS).
    pub accent: u8,
    /// Режим сглаживания текста (theme::TEXT_AA).
    pub text_aa: u8,
    /// Радужные скобки и направляющие отступов.
    pub rainbow: bool,
    /// Толщина шрифтов: 0 — средняя, 1 — обычная (theme::set_font_weight).
    pub font_weight: u8,
    /// Хинтинг DirectWrite (Windows): 0 — Natural Symmetric, 1 — GDI Classic.
    pub hint_mode: u8,
    pub recent: Vec<PathBuf>,
    /// JDK, добавленные вручную (Add JDK from disk…).
    pub jdks: Vec<PathBuf>,
    /// Последние команды Run Anything.
    pub run_history: Vec<String>,
    /// AI-агент: протокол, адрес, ключ, модель, усилие.
    pub agent: ferrite_core::agent::AgentConfig,
    /// Разрешать без вопроса: чтение файлов, запись файлов, команды (по умолчанию — всё спрашивать).
    pub agent_auto_read: bool,
    pub agent_auto_write: bool,
    pub agent_auto_run: bool,
}

impl Default for Config {
    fn default() -> Self {
        // 13 px — размер шрифта редактора IntelliJ по умолчанию.
        Config {
            dark: true, font_size: 13.0, accent: 0, text_aa: 0, rainbow: false, font_weight: 0, hint_mode: 0, recent: Vec::new(), jdks: Vec::new(),
            run_history: Vec::new(),
            agent: Default::default(),
            agent_auto_read: false,
            agent_auto_write: false,
            agent_auto_run: false,
        }
    }
}

fn path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("ferrite-ide").join("config.txt"))
}

impl Config {
    pub fn load() -> Self {
        let mut c = Config::default();
        let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else { return c };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k.trim() {
                "dark" => c.dark = v.trim() == "true",
                "font_size" => c.font_size = v.trim().parse().unwrap_or(13.0f32).clamp(8.0, 40.0),
                "accent" => c.accent = v.trim().parse().unwrap_or(0),
                "text_aa" => c.text_aa = v.trim().parse().unwrap_or(0),
                "rainbow" => c.rainbow = v.trim() == "true",
                "font_weight" => c.font_weight = v.trim().parse().unwrap_or(0),
                "hint_mode" => c.hint_mode = v.trim().parse().unwrap_or(0),
                "recent" => c.recent.push(PathBuf::from(v.trim())),
                "jdk" => c.jdks.push(PathBuf::from(v.trim())),
                "cmd" => c.run_history.push(v.trim().to_string()),
                "agent_provider" => {
                    c.agent.provider = if v.trim() == "openai" { ferrite_core::agent::Provider::OpenAi } else { ferrite_core::agent::Provider::Anthropic }
                }
                "agent_url" => c.agent.base_url = v.trim().to_string(),
                "agent_key" => c.agent.api_key = v.trim().to_string(),
                "agent_model" => c.agent.model = v.trim().to_string(),
                "agent_effort" => c.agent.effort = v.trim().to_string(),
                "agent_auto_read" => c.agent_auto_read = v.trim() == "true",
                "agent_auto_write" => c.agent_auto_write = v.trim() == "true",
                "agent_auto_run" => c.agent_auto_run = v.trim() == "true",
                _ => {}
            }
        }
        c
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut s = format!(
            "dark={}\nfont_size={}\naccent={}\ntext_aa={}\nrainbow={}\nfont_weight={}\nhint_mode={}\n",
            self.dark, self.font_size, self.accent, self.text_aa, self.rainbow, self.font_weight, self.hint_mode
        );
        for r in &self.recent {
            s.push_str(&format!("recent={}\n", r.display()));
        }
        for j in &self.jdks {
            s.push_str(&format!("jdk={}\n", j.display()));
        }
        let provider = if self.agent.provider == ferrite_core::agent::Provider::OpenAi { "openai" } else { "anthropic" };
        s.push_str(&format!(
            "agent_provider={provider}\nagent_url={}\nagent_key={}\nagent_model={}\nagent_effort={}\nagent_auto_read={}\nagent_auto_write={}\nagent_auto_run={}\n",
            self.agent.base_url, self.agent.api_key, self.agent.model, self.agent.effort, self.agent_auto_read, self.agent_auto_write, self.agent_auto_run
        ));
        for h in &self.run_history {
            s.push_str(&format!("cmd={h}\n"));
        }
        let _ = std::fs::write(p, s);
    }

    pub fn push_recent(&mut self, p: PathBuf) {
        self.recent.retain(|x| x != &p);
        self.recent.insert(0, p);
        self.recent.truncate(10);
    }
}
