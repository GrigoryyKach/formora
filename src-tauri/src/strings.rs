//! The few strings the Rust side shows itself (tray menu, notifications). The windows use `src/i18n.ts`.

pub fn tr(lang: &str, key: &str) -> &'static str {
    let (en, ru, uk) = match key {
        "tray.panel" => ("Open panel", "Открыть панель", "Відкрити панель"),
        "tray.settings" => ("Settings", "Настройки", "Налаштування"),
        "tray.support" => ("Support the author ♥", "Поддержать автора ♥", "Підтримати автора ♥"),
        "tray.update" => ("Update available", "Доступно обновление", "Доступне оновлення"),
        "tray.exit" => ("Exit", "Выход", "Вихід"),
        "tray.tip" => ("Formora: hold the trigger key while dragging files", "Formora: зажмите клавишу при перетаскивании файлов", "Formora: утримуйте клавішу під час перетягування файлів"),
        "toast.done" => ("Done", "Готово", "Готово"),
        "toast.done.many" => ("Done: files converted", "Готово: файлов обработано", "Готово: файлів оброблено"),
        "toast.failed" => ("Could not finish", "Не удалось завершить", "Не вдалося завершити"),
        "toast.show" => ("Show in folder", "Показать в папке", "Показати в папці"),
        "toast.details" => ("Details", "Подробнее", "Докладніше"),
        "toast.cancelled" => ("Cancelled", "Отменено", "Скасовано"),
        "toast.noaudio" => ("This video has no sound", "В видео нет звука", "У відео немає звуку"),
        "toast.update" => ("A new version is available", "Доступна новая версия", "Доступна нова версія"),
        _ => ("", "", ""),
    };
    match lang {
        "ru" => ru,
        "uk" => uk,
        _ => en,
    }
}
