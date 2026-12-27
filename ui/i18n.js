// Язык интерфейса. Тексты в коде и разметке написаны по-русски, здесь лежит их английский перевод.
// Язык выбирается до первой отрисовки: из настроек (копия лежит в localStorage) или по языку системы.
const pickLang = (v) => (v === 'ru' || v === 'en' ? v : (navigator.language || '').toLowerCase().startsWith('ru') ? 'ru' : 'en');
const LANG = pickLang(localStorage.getItem('lang'));

const EN = {
  // шапка
  'Запуск…': 'Starting…', 'До текущего момента': 'Up to now', 'Обновить': 'Update', 'Клипы': 'Clips', 'Настройки': 'Settings',
  'Закрыть текущий файл записи и показать последние секунды': 'Close the current recording file and show the last seconds',
  'Записей пока нет. Запись начнётся сама, когда игра из пресета окажется на переднем плане.': 'No recordings yet. Recording starts by itself when a game from the list is in the foreground.',
  'Запись: ': 'Recording: ', 'Запись экрана': 'Screen recording', 'Записать экран': 'Record screen', 'Стоп': 'Stop', 'Запускаю…': 'Starting…', 'Остановить запись': 'Stop recording',
  'Нажми, чтобы отменить': 'Click to cancel', 'Писать весь экран, пока не остановишь': 'Record the whole screen until you stop it', 'Идёт запись': 'Recording', 'Ожидание': 'Idle', 'Нет связи с приложением': 'No connection to the app',
  'Аппаратный кодировщик не найден: запись пойдёт на процессоре и будет его нагружать': 'No hardware encoder found: recording will run on the CPU and load it',
  'Обновить до ': 'Update to ', 'Скачиваю обновление, программа перезапустится сама…': 'Downloading the update, the app will restart by itself…',
  'Не удалось обновить: ': 'Update failed: ',
  // управление
  'Назад (стрелка влево)': 'Back (left arrow)', 'Кадр назад (клавиша ,)': 'Previous frame (, key)', 'Пробел': 'Space',
  'Кадр вперёд (клавиша .)': 'Next frame (. key)', 'Вперёд (стрелка вправо)': 'Forward (right arrow)',
  'Скорость воспроизведения': 'Playback speed', '0,25×': '0.25×', '0,5×': '0.5×',
  'Сбросить увеличение (двойной клик по видео)': 'Reset zoom (double-click the video)', 'Увеличение ': 'Zoom ',
  'Громкость': 'Volume', 'Размер клипа': 'Clip size', 'Без сжатия': 'No compression', 'Сжать клип при сохранении, чтобы он влез в лимит мессенджера': 'Compress the clip on save so it fits a messenger limit',
  'Сжать до 10 МБ': 'Compress to 10 MB', 'Сжать до 25 МБ': 'Compress to 25 MB', 'Сжать до 50 МБ': 'Compress to 50 MB', 'Сжать до 100 МБ': 'Compress to 100 MB', 'Сжать до 500 МБ': 'Compress to 500 MB',
  'Окна': 'Windows', 'Поиск': 'Search', 'К предыдущей метке (клавиша [)': 'Previous mark ([ key)', 'К следующей метке (клавиша ])': 'Next mark (] key)',
  'Общее': 'Default', 'Качество записи этой игры': 'Recording quality for this game', 'Занята другой программой, выбери другую': 'Taken by another program, pick another one',
  'Сохранить клип': 'Save clip', 'Сжимаю…': 'Compressing…', 'Клип сохранён: ': 'Clip saved: ', 'Не удалось сохранить клип: ': 'Could not save the clip: ',
  'Сейчас': 'Now', 'Перейти к последнему моменту записи': 'Jump to the latest recorded moment',
  'Весь таймлайн': 'Whole timeline', 'Показать весь таймлайн': 'Show the whole timeline',
  'Для клипа зажми Shift, для отмены Esc': 'Hold Shift to make a clip, Esc to cancel', 'Продолжительность клипа: ': 'Clip length: ',
  'Не удалось открыть сегмент записи': 'Could not open a recording segment', 'Показать в папке': 'Show in folder',
  ' с': ' s', ' МБ': ' MB', ' ГБ': ' GB', ' из ': ' of ',
  // окна игры
  'Все окна': 'All windows', 'К предыдущему отрезку этого окна': 'Previous part with this window', 'К следующему отрезку этого окна': 'Next part with this window',
  'Найти отрезки, где было активно это окно игры': 'Find the parts where this game window was active',
  'Записей с этим окном в кэше нет': 'No recordings with this window',
  // клипы
  'Клип': 'Clip', 'Открыть': 'Open', 'В корзину': 'Move to Recycle Bin', 'Клипов пока нет': 'No clips yet', 'Папка': 'Folder', 'Закрыть': 'Close',
  // настройки
  'Общие': 'General', 'Запись': 'Recording', 'Игры': 'Games', 'Горячие клавиши': 'Hotkeys',
  'Язык': 'Language', 'Авто': 'Auto', 'Запускать с Windows': 'Start with Windows', 'Повтор: секунд назад': 'Replay: seconds back', 'Шаг перемотки, с': 'Skip step, s',
  'Папка записи': 'Recording folder', 'Папка клипов': 'Clips folder', 'Обзор': 'Browse', 'Место под записи, ГБ': 'Space for recordings, GB',
  'Запись после выхода из игры, с': 'Keep recording after leaving the game, s', 'Качество': 'Quality', 'Кадров в секунду': 'Frames per second',
  'Кодировщик': 'Encoder', 'Процессор': 'CPU', 'Записывать микрофон': 'Record microphone',
  'Монитор ': 'Monitor ', 'основной': 'main', 'Записывать с этого монитора': 'Record from this monitor',
  'Экономное · 3 ГБ/час': 'Low · 3 GB/hour', 'Среднее · 4,5 ГБ/час': 'Medium · 4.5 GB/hour', 'Обычное · 6 ГБ/час': 'Normal · 6 GB/hour', 'Высокое · 12 ГБ/час': 'High · 12 GB/hour',
  'Своё · ': 'Custom · ', ' кбит/с': ' kbps',
  'Игра': 'Game', 'Файл программы': 'Program file', 'Запущенные сейчас программы': 'Programs running now',
  'Записывать эту игру': 'Record this game', 'Название': 'Name', 'Удалить': 'Remove', 'Без названия': 'Untitled',
  'Добавить игру…': 'Add a game…', 'Другая: ввести вручную': 'Other: type it in',
  'Мгновенный повтор': 'Instant replay', 'Длина клипа, с': 'Clip length, s', 'Поставить метку': 'Add a mark', 'Нажмите клавиши': 'Press keys',
  'Отмена': 'Cancel', 'ОК': 'OK',
  'Не удалось сохранить настройки: ': 'Could not save settings: ',
  // проверка
  'Проверка': 'Check', 'Проверить запись': 'Test recording', 'Секундная проба, файл сразу удаляется': 'A one-second test, the file is deleted right away',
  'Отчёт': 'Report', 'Собрать проверку и журналы в один файл, чтобы отправить тому, кто помогает': 'Put the check and the logs into one file to send to whoever is helping you',
  'Не удалось собрать отчёт: ': 'Could not make the report: ', ' — нажми, чтобы открыть проверку': ' (click to open the check)',
  'Связь с OBS': 'OBS connection', 'Пробная запись': 'Test recording',
  // подготовка
  'Куда сохранять': 'Where to save', 'Записи': 'Recordings', 'Готово': 'Done',
  'Записи займут до ': 'Recordings take up to ', ', старые удаляются сами': ', old ones are removed automatically',
  'Осталось поставить': 'Still to install', '190 МБ': '190 MB', '120 МБ': '120 MB', 'Установить': 'Install', 'Повторить': 'Retry',
  'Не получилось: ': 'Failed: ', 'OBS Studio: обновить с версии ': 'OBS Studio: update from version ',
  // названия записей, которые даёт сама программа
  'Вручную': 'Manual',
};

// Сообщения, которые приходят от фоновой части. Заменяются по вхождению, длинные раньше коротких.
const EN_BACK = Object.entries({
  'Устанавливаю OBS Studio — разрешите в окне Windows': 'Installing OBS Studio: allow it in the Windows prompt',
  'Ищу последнюю версию OBS': 'Looking for the latest OBS', 'Скачиваю OBS Studio': 'Downloading OBS Studio', 'Проверяю OBS Studio': 'Checking OBS Studio',
  'Скачиваю ffmpeg': 'Downloading ffmpeg', 'Проверяю ffmpeg': 'Checking ffmpeg', 'Распаковываю ffmpeg': 'Unpacking ffmpeg', 'Начинаю': 'Starting', 'Готово': 'Done',
  'в OBS выключен websocket: закройте OBS, приложение включит его само': 'websocket is off in OBS: close OBS and the app will turn it on',
  'идёт запись: обновление можно поставить после её остановки': 'recording is on: update after it stops',
  'отрезок слишком длинный для': 'the range is too long for', 'МБ: выбери размер больше или отрезок короче': 'MB: pick a bigger size or a shorter range',
  'установка OBS завершилась, но программа не найдена': 'OBS setup finished but the program was not found',
  'OBS сейчас открыт. Закрой его (значок в трее → «Выход») и нажми «Повторить»': 'OBS is open. Quit it (tray icon → Exit) and press Retry',
  'установка OBS отменена или не удалась': 'OBS setup was cancelled or failed',
  'контрольная сумма установщика OBS не совпала': 'OBS installer checksum does not match',
  'контрольная сумма ffmpeg не совпала': 'ffmpeg checksum does not match',
  'не удалось узнать последнюю версию OBS': 'could not find the latest OBS version',
  'не удалось запустить установку OBS': 'could not start OBS setup',
  'не удалось распаковать ffmpeg': 'could not unpack ffmpeg',
  'не удалось отправить клип в корзину': 'could not move the clip to the Recycle Bin',
  'это не клип из папки клипов': 'not a clip from the clips folder',
  'не удалось запустить': 'could not start', 'загрузка не удалась': 'download failed',
  'GitHub не ответил': 'GitHub did not answer', 'в релизе нет нужного файла': 'the release has no such file', 'нет адреса файла': 'no file address',
  'OBS Studio не установлен': 'OBS Studio is not installed', 'нет связи с OBS': 'no connection to OBS',
  'OBS ещё дописывает прошлую запись': 'OBS is still finishing the previous recording',
  'OBS не начал запись, повторяю': 'OBS did not start recording, retrying',
  'не запустился, пробую следующий': 'did not start, trying the next one', 'не запустился': 'did not start', 'пробую следующий': 'trying the next one',
  'в OBS уже идёт запись, настройка отложена': 'OBS is already recording, setup postponed',
  'OBS не сохраняет настройки профиля': 'OBS does not save profile settings',
  'OBS не видит ни одного монитора': 'OBS sees no monitors', 'OBS отклонил подключение': 'OBS refused the connection',
  'OBS закрыл соединение': 'OBS closed the connection', 'OBS не готов': 'OBS is not ready', 'OBS не ответил': 'OBS did not answer',
  'отрезок слишком короткий': 'the range is too short', 'в этом отрезке нет записи': 'nothing is recorded in this range',
  'новых версий нет': 'no new versions', 'занята другой программой': 'is taken by another program',
  'не удалось разобрать клавишу': 'could not read the key', 'клавиша': 'key', 'кодировщик': 'encoder', 'ошибка': 'error', 'код': 'code',
  'нет связи с приложением': 'no connection to the app',
  // проверка
  'нельзя писать в ': 'cannot write to ', ', взята запасная ': ', using a spare one: ', 'папка не выбрана': 'no folder selected',
  'Ничего делать не нужно. Свою папку можно выбрать в разделе «Запись»': 'Nothing to do. You can pick your own folder in the Recording section',
  'сюда нельзя писать': 'cannot write here', 'Выбери другую папку в разделе «Запись»': 'Pick another folder in the Recording section',
  'мало места: свободно': 'low on space: free', 'Освободи место на диске или выбери другую папку': 'Free up disk space or pick another folder', ', свободно ': ', free ', ' ГБ': ' GB',
  'но он недоступен, пишет': 'but it is not available, recording with', 'выбран ': 'selected ', 'процессор, выбран в настройках': 'CPU, selected in settings',
  'Обнови драйвер видеокарты или поставь «Авто»': 'Update the graphics driver or choose Auto',
  'не успевал за игрой, настройки облегчены': 'could not keep up with the game, using lighter settings',
  'Если игра тормозит, снизь качество или число кадров в разделе «Запись»': 'If the game stutters, lower the quality or frame rate in the Recording section',
  'не запустился в OBS, пишет процессор': 'did not start in OBS, recording with the CPU',
  'Обнови драйвер видеокарты и нажми «Проверить запись»': 'Update the graphics driver and press Test recording',
  'OBS не может писать через эту видеокарту NVIDIA': 'OBS cannot record with this NVIDIA card', ', драйвер ': ', driver ', ', пишет процессор': ', recording with the CPU',
  'Обнови драйвер NVIDIA. Если карта старая, это не поможет: поставь качество «Экономное» и 30 кадров': 'Update the NVIDIA driver. If the card is old, that will not help: set quality to Low and 30 fps',
  'видеокарта для записи не подходит': 'the graphics card cannot be used for recording', 'процессор': 'CPU',
  'занят другой программой': 'is taken by another program', 'порт ': 'port ', 'Закрой её или поменяй порт в OBS: Сервис → Настройки сервера WebSocket': 'Close it or change the port in OBS: Tools → WebSocket Server Settings',
  'OBS сейчас закрыт, программа запустит его сама': 'OBS is closed now, the app will start it', 'в OBS выключен websocket': 'websocket is off in OBS',
  'Закрой OBS: программа включит websocket сама': 'Close OBS: the app will turn websocket on',
  'OBS запущен, но не отвечает': 'OBS is running but does not respond', 'OBS запускается': 'OBS is starting',
  'Закрой OBS совсем: значок в трее → «Выход», не выходит — через диспетчер задач. Программа запустит его сама': 'Quit OBS completely: tray icon → Exit, or use Task Manager. The app will start it',
  'Похоже, папку закрыла защита Windows («Контролируемый доступ к папкам»). Выбери папку вне «Видео» и «Документов», например C:\\Replay': 'Windows protection (Controlled folder access) seems to block this folder. Pick a folder outside Videos and Documents, for example C:\\Replay',
  'запись идёт': 'recording now', 'Исправь пункты выше и нажми «Проверить запись». Не помогло — отправь отчёт': 'Fix the items above and press Test recording. If that does not help, send the report',
  'не получилась': 'failed', 'получилась': 'worked', 'без OBS запись невозможна': 'cannot record without OBS',
  'не делается, пока открыто окно OBS': 'not done while the OBS window is open', 'Закрой окно OBS': 'Close the OBS window',
  'Нажми «Проверить запись»': 'Press Test recording', 'проверяю…': 'checking…',
  'слишком старая, нужна': 'is too old, needs', ' или новее': ' or newer', 'версия ': 'version ', 'Обнови OBS с сайта obsproject.com': 'Update OBS from obsproject.com',
  'не найден, без него не сохраняются клипы': 'not found, clips cannot be saved without it', 'не найден': 'not found',
  'Поставь OBS с сайта obsproject.com, программа найдёт его сама': 'Install OBS from obsproject.com, the app will find it', 'Закрой настройки и нажми «Установить»': 'Close settings and press Install',
  'включено: ': 'enabled: ', 'ни одна игра не включена, запись сама не начнётся': 'no game is enabled, recording will not start by itself', 'Добавь игру в разделе «Игры»': 'Add a game in the Games section',
  'заняты другой программой': 'taken by another program', 'Выбери другие в разделе «Горячие клавиши»': 'Pick others in the Hotkeys section', 'работают': 'working', 'есть': 'OK',
  'OBS не начинает запись. OBS пишет': 'OBS does not start recording. OBS says', 'OBS не начинает запись и не пишет почему': 'OBS does not start recording and gives no reason',
  'OBS перестал отвечать во время настройки': 'OBS stopped responding during setup', 'OBS при запуске показал окно': 'OBS showed a window at start', 'и ждёт ответа': 'and is waiting for an answer',
  'внутренний сбой, записи нет: закрой программу через трей и запусти снова': 'internal failure, not recording: quit from the tray and start the app again',
  'не хватает места на диске или нельзя писать в папку загрузки': 'not enough disk space or the download folder is not writable',
  'нет связи с сервером загрузки': 'no connection to the download server', 'Проверь интернет, VPN и антивирус': 'Check your internet, VPN and antivirus',
  'Повтори или поставь OBS с сайта obsproject.com': 'Try again or install OBS from obsproject.com',
  'OBS не может писать в папку записи': 'OBS cannot write to the recording folder', 'в папку записи нельзя писать': 'the recording folder is not writable',
  'не удалось создать папку записи': 'could not create the recording folder', 'Выбери другую в настройках': 'Pick another one in settings',
}).sort((a, b) => b[0].length - a[0].length);

const t = (s) => (LANG === 'en' && EN[s] !== undefined ? EN[s] : s);
// Перевод сообщения от фоновой части.
const tb = (s) => {
  s = '' + s;
  if (LANG !== 'en') return s;
  for (const [ru, en] of EN_BACK) s = s.split(ru).join(en);
  return s;
};
// Дробное число: в русском с запятой.
const dec = (s) => (LANG === 'en' ? String(s) : String(s).replace('.', ','));

// Переводит разметку страницы: тексты, подсказки и поля-заглушки.
function applyLang() {
  document.documentElement.lang = LANG;
  if (LANG !== 'en') return;
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const s = n.nodeValue.trim();
    if (s && EN[s] !== undefined) n.nodeValue = n.nodeValue.replace(s, EN[s]);
  }
  for (const el of document.querySelectorAll('[title], [placeholder]')) {
    for (const a of ['title', 'placeholder']) {
      const v = el.getAttribute(a);
      if (v && EN[v] !== undefined) el.setAttribute(a, EN[v]);
    }
  }
}

// Сверяет язык с настройками. Если он другой, запоминает его и перезагружает окно.
function syncLang(v) {
  if ((localStorage.getItem('lang') || 'auto') !== (v || 'auto')) localStorage.setItem('lang', v || 'auto');
  if (pickLang(v) === LANG) return false;
  location.reload();
  return true;
}
