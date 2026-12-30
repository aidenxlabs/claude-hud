pub fn message(key: &str, language: usize) -> &str {
    match key {
        "label.context" => ["Context", "上下文", "上下文", "Contexto"][language],
        "label.usage" => ["Usage", "用量", "用量", "Uso"][language],
        "label.weekly" => ["Weekly", "本周", "本週", "Semanal"][language],
        "label.approxRam" => ["Approx RAM", "内存", "記憶體", "RAM aprox."][language],
        "label.promptCache" => ["Cache", "缓存", "快取", "Cache"][language],
        "label.cacheHitRate" => ["Cache hit", "缓存命中", "快取命中", "Acerto de cache"][language],
        "label.rules" => ["rules", "规则", "規則", "regras"][language],
        "label.hooks" => ["hooks", "钩子", "Hook", "hooks"][language],
        "label.cost" => ["Cost", "费用", "費用", "Custo"][language],
        "label.today" => ["Today", "今日", "今日", "Hoje"][language],
        "label.week" => ["Week", "本周", "本週", "Semana"][language],
        "label.tokens" => ["Tokens", "词元", "Token", "Tokens"][language],
        "label.lastTurn" => ["Last turn", "上一轮", "上一輪", "Último turno"][language],
        "label.sessionStarted" => ["Started", "开始", "開始", "Início"][language],
        "label.lastReply" => ["Last reply", "上次回复", "上次回覆", "Última resposta"][language],
        "label.advisor" => ["Advisor", "顾问", "顧問", "Consultor"][language],
        "label.worktrees" => ["Worktrees", "工作树", "工作樹", "Worktrees"][language],
        "label.compactions" => ["Compactions", "压缩次数", "壓縮次數", "Compactações"][language],
        "label.agents" => ["Agents", "代理", "代理", "Agentes"][language],
        "label.workflows" => ["Workflows", "工作流", "工作流", "Fluxos"][language],
        "status.limitReached" => {
            ["Limit reached", "已达上限", "已達上限", "Limite atingido"][language]
        }
        "status.allTodosComplete" => [
            "All todos complete",
            "全部完成",
            "全部完成",
            "Todas as tarefas concluídas",
        ][language],
        "status.expired" => ["expired", "已过期", "已過期", "expirado"][language],
        "format.resets" => ["resets", "重置于", "重置於", "reinicia"][language],
        "format.resetsIn" => ["resets in", "重置剩余", "重置剩餘", "reinicia em"][language],
        "format.absoluteTime" => ["at {time}", "{time}", "{time}", "às {time}"][language],
        "format.untilTime" => ["until {time}", "至 {time}", "至 {time}", "até {time}"][language],
        "format.in" => ["in", "输入", "輸入", "entrada"][language],
        "format.cache" => ["cache", "缓存", "快取", "cache"][language],
        "format.out" => ["out", "输出", "輸出", "saída"][language],
        "format.tok" => ["tok", "词元", "tok", "tok"][language],
        "format.tokPerSec" => ["tok/s", "tok/s", "tok/s", "tok/s"][language],
        "format.justNow" => ["just now", "刚刚", "剛剛", "agora"][language],
        "format.relativeTime" => {
            ["{value} ago", "{value} 前", "{value} 前", "há {value}"][language]
        }
        "format.elapsed" => [
            "{value}% elapsed",
            "已过 {value}%",
            "已過 {value}%",
            "{value}% decorrido",
        ][language],
        "format.autoCompact" => [
            "auto-compact {value}%",
            "自动压缩 {value}%",
            "自動壓縮 {value}%",
            "compactação automática {value}%",
        ][language],
        "init.initializing" => [
            "[claude-hud] Initializing...",
            "[claude-hud] 正在初始化...",
            "[claude-hud] 正在初始化...",
            "[claude-hud] Inicializando...",
        ][language],
        "init.macosNote" => [
            "[claude-hud] Note: On macOS, you may need to restart Claude Code for the HUD to appear.",
            "[claude-hud] 注意：在 macOS 上，您可能需要重启 Claude Code 才能显示 HUD。",
            "[claude-hud] 注意：在 macOS 上，您可能需要重新啟動 Claude Code 才能顯示 HUD。",
            "[claude-hud] Observação: no macOS, talvez seja necessário reiniciar o Claude Code para o HUD aparecer.",
        ][language],
        _ => key,
    }
}
