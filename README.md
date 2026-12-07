# Quick Replay for OBS

Повторы и клипы для любой игры. Как запись в Steam, но без Steam.

## Установка

[Скачать](../../releases/latest). Нужны Windows и [OBS Studio](https://obsproject.com/).

Установщик без подписи: «Подробнее» → «Выполнить в любом случае».

## Как пользоваться

1. Настройки → Игры → добавь файл игры, например `game.exe`.
2. Играй. Запись идёт сама.
3. Открой программу из трея и отмотай назад.
4. Shift + протянуть по таймлайну → «Сохранить клип».

`Ctrl+Shift+R` повтор · `Ctrl+Shift+S` клип на 30 секунд · `Ctrl+Shift+M` метка

Пишется весь экран. Микрофон не пишется.

## Сборка

```powershell
npm install
```

```powershell
npm run tauri build -- --no-bundle
```

[MIT](LICENSE)
