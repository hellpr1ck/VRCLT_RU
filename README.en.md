# VRCLT

**Voice translation and live captions for VRChat, Discord, and other Windows applications.**

[Русская версия](README.md) · [Latest release](https://github.com/hellpr1ck/VRCLT_RU/releases/latest) · [Source code](https://github.com/hellpr1ck/VRCLT_RU)

![VRCLT main window](docs/images/native-console-en.png)

## What VRCLT does

VRCLT processes two independent audio channels:

- **My voice → other people.** It listens to your microphone, recognizes speech, translates it into your selected language, and can play the translated voice through a Windows audio device. The microphone channel translates Russian speech.
- **Other people → me.** It captures audio from a selected application and displays Russian subtitles. You can also play the translated incoming speech through your headphones.

Profiles are available for **VRChat**, **Discord**, and a **Custom application**.

### Speech recognition

- **Voice Kit** — cloud speech recognition; requires an API key.
- **Whisper tiny** — local speech recognition using CPU or NVIDIA CUDA. The model and selected runtime are installed separately.

### Translation

Choose a primary translation service:

- **Google Translate**
- **MyMemory**
- **LibreTranslate**
- **Argos Translate** — local translation after Argos and the required language pair have been installed manually.

If the selected service fails or returns an invalid translation, VRCLT automatically tries the remaining services. When Argos is selected, it is tried first and online services are used as fallbacks.

### Voice synthesis

- **Voice Kit** — cloud voice synthesis; requires an API key.
- **Kokoro** — local neural text-to-speech.
- **Piper** — local text-to-speech with a live catalogue of voices and speaker variants.

For Kokoro and Piper, choose a language and one voice. VRCLT downloads only the files needed for that selection. The Python engine packages and ONNX Runtime are installed automatically during the first voice installation.

### VRChat features

- Send translated text to the VRChat Chatbox through OSC.
- Control translation and captions from VRChat using avatar OSC parameters.
- Show a subtitle overlay in SteamVR and a wrist menu.
- Open the VRCLT control panel in the SteamVR Dashboard.

Desktop captions are available for Discord and other applications. The desktop caption window is click-through.

Other features include optional speech filtering, voice activity detection, a system tray, global hotkeys, and automatic updates.

## Installation

1. Open the [latest releases page](https://github.com/hellpr1ck/VRCLT_RU/releases/latest).
2. Download either **vrclt-vX.Y.Z-windows-x64.exe** or **vrclt-vX.Y.Z-windows-x64.zip**. SHA-256 checksum files are provided alongside the downloads.
3. If you downloaded the ZIP, extract it to its own folder and run **vrclt.exe**.
4. Keep VRCLT in a folder where Windows allows it to write files. Local models and runtimes are stored next to the executable under **data/models/**.
5. On first launch, open **Settings** and configure the application profile, services, and audio devices. Then click **Start translation**.

An internet connection is required for cloud services and model downloads. SteamVR is only required for the VR dashboard panel, overlay, and wrist menu.

### System requirements

- Windows x64.
- A microphone and an audio output device.
- Capturing audio from one specific process requires Windows process-loopback capture support (build 20348 or later). On unsupported systems, you can enable system-audio capture instead; VRCLT will then receive desktop audio rather than audio from only the selected process.
- [SteamVR](https://store.steampowered.com/app/250820/SteamVR/) installed and running for VR features.
- The Microsoft Visual C++ Redistributable may be required if Windows reports a missing VCRUNTIME or MSVCP component.

[Microsoft Visual C++ Redistributable x64](https://aka.ms/vc14/vc_redist.x64.exe) · [Microsoft documentation](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/)

## First-time setup

### 1. Application

Under **Settings → Application**, choose a profile:

- **VRChat** — captures VRChat.exe, enables OSC, and provides the VR overlay and wrist menu.
- **Discord** — captures Discord.exe, uses desktop captions, and supports voice translation.
- **Custom** — select another Windows application that is currently playing audio.

For Discord Canary or PTB, you may need to enter DiscordCanary.exe or DiscordPTB.exe.

### 2. Services

Under **Services**, configure speech recognition, translation, and voice synthesis separately.

For Voice Kit, create an API key in the [Voice Kit account page](https://ttsapi.ru/account) and paste it into the API-key field. The same key is used for cloud recognition and/or voice synthesis.

For local voice synthesis, install Python:

- **Kokoro:** Python 3.10–3.13.
- **Piper:** Python 3.9–3.13.

**Python 3.13 x64** is a convenient choice supported by both engines.

1. Download the Windows installer (64-bit) from the [official Python downloads page](https://www.python.org/downloads/windows/).
2. Open PowerShell after installation and verify:

   ~~~powershell
   py -3.13 --version
   py -3.13 -m pip --version
   ~~~

3. Return to VRCLT, select Kokoro or Piper, choose a language and voice, and click **Install selected voice**.

On first installation, VRCLT locates a compatible Python version, installs the engine packages and ONNX Runtime, then downloads the model and selected voice. This can take several minutes. The installer shows the current step and elapsed time; percentage, speed, and remaining time are shown when the download server provides a file size.

### 3. Audio devices

Under **Audio devices**:

- Select the microphone you speak into.
- Select the device where VRCLT should play translated speech.
- Adjust voice volume and optional monitoring.

**Important for voice chat:** selecting ordinary speakers or headphones lets you hear the translation, but does not automatically send that audio into your voice-chat microphone. To send translated speech to Discord or VRChat, a virtual mixer such as Voicemeeter is convenient:

1. Select **Voicemeeter Input** as the translated-voice output in VRCLT.
2. In Voicemeeter, route that audio to virtual output B1.
3. Select **Voicemeeter Out B1** as the microphone in Discord or VRChat.

[Download Voicemeeter](https://vb-audio.com/Voicemeeter/) · [User guide](https://voicemeeter.com/)

VRCLT itself does not require VB-CABLE. Voicemeeter is an optional way to route audio.

## Setting up VRChat

1. Start VRChat and SteamVR.
2. Open the VRChat Action Menu.
3. Go to **OSC → Enabled** and turn OSC on.
4. Select the VRChat profile in VRCLT and enable the features you need in Settings.

Official instructions: [VRChat OSC Overview](https://docs.vrchat.com/docs/osc-overview).

## Argos Translate (optional)

Argos can be used as a local translation service. Install Python and the Argos package, then download the language pairs you need. For example, to translate between Russian and English:

~~~powershell
py -3 -m pip install argostranslate
argospm update
argospm install translate-ru_en
argospm install translate-en_ru
~~~

Catalogue and instructions: [Argos Translate](https://github.com/argosopentech/argos-translate).

If the local pair is missing or Argos fails, VRCLT continues to the online translation fallbacks.

## Global hotkeys

Defaults:

| Shortcut | Action |
| --- | --- |
| Ctrl + Alt + T | Toggle microphone translation |
| Ctrl + Alt + S | Toggle incoming captions |

Hotkeys remain active while SteamVR is running. They can be changed in the configuration file.

## Data locations

- Settings and API keys: **%LOCALAPPDATA%\\vrclt\\config.yaml**.
- Local models and runtimes: **data/models/** next to **vrclt.exe**.
- Automatic updates are enabled by default. Updates are downloaded automatically and installed after VRCLT exits.

The configuration file stores the Voice Kit API key as plain text. Keep it private and do not share the file.

## Privacy

When cloud recognition is selected, audio is sent to Voice Kit. When a cloud translation service is used, recognized text is sent to that service. Voice Kit cloud synthesis also sends the translated text to Voice Kit.

Whisper recognizes speech locally; Kokoro and Piper synthesize speech locally; Argos translates locally when the required language pair is installed and available. If Argos fails, the application may use online translation fallbacks.

## Troubleshooting

**I cannot hear the translated voice.** Check the VRCLT output device and volume, then check the selected microphone in Discord or VRChat. Use a virtual mixer to route translated audio into the voice-chat microphone.

**Captions do not appear.** Check that the correct process is selected (VRChat.exe, Discord.exe, or another app) and that it is playing audio. If process-specific capture is not supported on your Windows version, enable system-audio capture instead.

**Kokoro or Piper will not install.** Make sure Python 3.13 x64 is installed and that the Python and pip version checks above work. Piper also supports Python 3.9–3.12; Kokoro supports Python 3.10–3.12.

**VRChat Chatbox or in-VR controls do not work.** Make sure OSC is enabled in the VRChat Action Menu and that VRCLT is using the VRChat profile.

**Whisper CUDA does not start.** Select CPU in Whisper settings or check your NVIDIA GPU and driver compatibility.

## Useful links

- [Download VRCLT](https://github.com/hellpr1ck/VRCLT_RU/releases/latest)
- [Source code and issue tracker](https://github.com/hellpr1ck/VRCLT_RU)
- [Python for Windows](https://www.python.org/downloads/windows/)
- [Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/)
- [VRChat](https://hello.vrchat.com/)
- [Discord](https://discord.com/download)
- [SteamVR](https://store.steampowered.com/app/250820/SteamVR/)
- [VRChat OSC](https://docs.vrchat.com/docs/osc-overview)
- [Voicemeeter](https://vb-audio.com/Voicemeeter/)
- [Argos Translate](https://github.com/argosopentech/argos-translate)

## License

VRCLT is distributed under the MIT license. Third-party licenses are available in [licenses](licenses) and in the **About** window. VRCLT is an independent project and is not affiliated with VRChat, Discord, Valve, or VB-Audio.
