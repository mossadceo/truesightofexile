# Player Hideouts

В `restore.zip` лежит патч для возврата Player Hideouts, включая журнал, каталог наград, маршруты, интерфейс и тесты. Архив хранится в Git и не входит в сборку. Патч восстанавливает состояние `f6a1ee3` без Uncharted Waters и Fog Ships.

Для восстановления в чистой рабочей копии выполните из корня проекта в PowerShell

```powershell
Expand-Archive .\archive\player-hideouts\restore.zip .\target\diagnostics\player-hideouts -Force
git apply --check target/diagnostics/player-hideouts/restore.patch
if ($LASTEXITCODE -eq 0) { git apply target/diagnostics/player-hideouts/restore.patch }
```

Если код изменился и проверка не проходит, используйте коммит `f6a1ee3` как образец для ручного переноса. После восстановления запустите тесты и `.\build.ps1`. Наличие данных о наградах в клиенте игры нужно проверить отдельно.

Архив не содержит пользовательских данных. Существующие журналы `*.hideouts.json` остаются рядом с профилями. При пересохранении профиля новая версия удаляет устаревшие поля настроек.
