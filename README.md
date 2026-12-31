# SMTC — Smart Discord Rich Presence

A lightweight, feature-packed Windows app written in Rust that turns your Discord status into a live showcase of whatever you're listening to or working on. It captures media from Windows (SMTC) as well as active desktop windows — from Spotify, Yandex Music, and browsers to creative tools like **After Effects, FL Studio**, and more.

### Preview / Пример работы
<table>
  <tr>
    <td align="center"><b>Settings / Настройки</b></td>
    <td align="center"><b>Live Lyrics / Текст песен</b></td>
  </tr>
  <tr>
    <td align="center"><img src="https://github.com/user-attachments/assets/b7d87336-777b-4c1a-9830-5c18158e3689" width="380" alt="Settings UI"></td>
    <td align="center"><img src="https://github.com/user-attachments/assets/2a807b70-2b0b-408d-8913-d11e1daf44c6" width="420" alt="Live Lyrics"></td>
  </tr>
  <tr>
    <td align="center" colspan="2"><b>Discord RPC / Профиль</b></td>
  </tr>
  <tr>
    <td align="center" colspan="2"><img src="https://github.com/user-attachments/assets/02aeadcc-795b-4734-82e7-7fb764f86229" width="650" alt="Discord RPC"></td>
  </tr>
</table>


### What it can do
* **Works out of the box:** Comes with a built-in default Discord Client ID (`1587976139144437883`), so you don't need to register anything in the Discord Developer Portal unless you want a custom activity title.
* **Clean GUI & Tray mode:** Configure everything through a sleek dark interface — no manual config editing required. Minimize it to the system tray and enable auto-start with Windows.
* **Music + Active Apps:** Tracks both media players and active desktop windows, letting you choose priority (*Music → Apps* or vice versa) and prevent browsers from overriding your music.
* **Built-in Live Lyrics:** Dedicated lyrics tab (`♪ Текст` / `♪ Lyrics`) right inside the app to view synchronized lyrics of the currently playing song.
* **Smart Covers & RAM Display:** Automatically fetches album art via **iTunes, Deezer, or SMTC**, optionally displays how much RAM the active program is using, and includes track progress bars and process ignore lists (`chrome.exe`, etc.). *(Note: Discord's icon/name database feature is currently not working).*
* **Bilingual UI:** Switch between English and Russian in one click.

---

# SMTC — Умный Discord Rich Presence

Лёгкая и функциональная программа на Rust для Windows с удобным интерфейсом, которая красиво выводит в статус Discord то, что ты сейчас слушаешь или в чём работаешь. Подхватывает как музыку из системного плеера (Spotify, Яндекс Музыка, браузеры, AIMP), так и любые активные окна — от **After Effects и FL Studio** до игр и рабочих программ.

### Что умеет программа
* **Работает сразу «из коробки»:** в программу уже вшит базовый Discord Client ID (`1587976139144437883`), поэтому не нужно ничего регистрировать в Discord — скачал и сразу пользуешься.
* **Удобный интерфейс + трей:** все настройки переключаются прямо в окне программы в пару кликов, есть сворачивание в трей и автозапуск вместе с Windows.
* **Музыка + любые программы:** отслеживает не только треки, но и активные окна. Можно настроить приоритет (*Музыка → Программы*) и запретить браузеру перебивать играющую музыку.
* **Встроенный текст песен:** прямо в окне программы есть вкладка (`♪ Текст`) с текстом текущего трека.
* **Обложки и показ ОЗУ:** сама подтягивает обложки из **iTunes, Deezer или SMTC**, умеет отображать потребление оперативной памяти активной программой, полоску времени трека и поддерживает чёрный список процессов (`chrome.exe` и др.). *(Примечание: база иконок и имён Discord временно не работает).*
* **Два языка интерфейса:** переключается между русским и английским в один клик.
