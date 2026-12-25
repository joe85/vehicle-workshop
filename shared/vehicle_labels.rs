//! Generate the VISE script locally, including when migrating a collection.
//! Never execute code supplied by a vehicle or a collection.
use std::collections::BTreeMap;
use std::fmt::Write;

pub const SCRIPT: &str = "vehicle-workshop-identifiers.luau";
pub type Labels = BTreeMap<u32, String>;

pub fn valid(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 255 && !text.chars().any(char::is_control)
}

pub fn script(labels: &Labels) -> Result<String, &'static str> {
    if labels.is_empty() || labels.len() > 512 {
        return Err("Invalid number of vehicle labels");
    }
    let mut out = String::from("-- Vehicle Workshop generated identifiers\nlocal pending = {\n");
    for (key, text) in labels {
        if *key == 0 || !valid(text) {
            return Err("Invalid vehicle label");
        }
        // Encode only data. No quotes, control sequences or source delimiters
        // from an imported DLC may escape the Luau string literal.
        let quoted = text.replace('\\', "\\\\").replace('"', "\\\"");
        writeln!(out, "    [0x{key:08X}] = \"{quoted}\",").unwrap();
    }
    out.push_str(r#"}
local delay, attempts = 0, 0
vise.on_tick(function(dt)
    if not next(pending) then return end
    delay = delay - dt
    if delay > 0 then return end
    delay = 1
    attempts = attempts + 1
    if not vise.gameui or not vise.gameui.text_set then
        if attempts == 1 then vise.log("[Workshop] VISE text_set unavailable") end
        return
    end
    for key, text in pairs(pending) do
        local ok, registered, reason = pcall(vise.gameui.text_set, key, text)
        if ok and registered then
            pending[key] = nil
        elseif attempts == 1 or attempts == 30 then
            vise.log("[Workshop] Label " .. tostring(key) .. " pending: " .. tostring(reason or registered))
        end
    end
end)
"#);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_data() {
        let code = script(&Labels::from([(7, "GT \"X\" \\ 雪".into())])).unwrap();
        assert!(code.contains("[0x00000007] = \"GT \\\"X\\\" \\\\ 雪\","));
        for bad in ["\0", "a\nb", " ", &"字".repeat(86)] {
            assert!(script(&Labels::from([(1, bad.into())])).is_err());
        }
    }
}
