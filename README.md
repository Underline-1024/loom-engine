<h1 align="center">Loom Engine</h1>

<p align="center">
  <em>An LLM-powered narrative engine and text RPG.</em>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-orange?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/TUI-Ratatui-blue?logo=windowsterminal&logoColor=white" alt="TUI">
  <img src="https://img.shields.io/badge/LLM-Agent-green?logo=openai&logoColor=white" alt="LLM Agent">
</p>

<p align="center">
  <img src="./assets/main_menu.png" alt="main menu" width="48%">
  <img src="./assets/gameplay.png" alt="gameplay" width="48%">
</p>

<p align="center">
  <a href="./README.zh-CN.md">简体中文</a> | <a href="./README.md">English</a>
</p>

## Table of Contents

-   [Quick Start](#quick-start)
    -   [Configuration](#configuration)
    -   [Usage](#usage)
-   [Local Development & Building from Source](#️-local-development--building-from-source)
-   [Core Features](#core-features)
-   [Future Plans](#-future-plans)
-   [Settings Guide](#settings-guide)
-   [Keyboard Shortcuts](#keyboard-shortcuts)
-   [License](#-license)

## 🚀 Quick Start

> If you encounter any issues while using this project or have any ideas or suggestions, feel free to reach out! You can contact me via [loom-engine@outlook.com](loom-engine@outlook.com), or share your feedback and start a discussion through [Issues](https://github.com/Underline-1024/loom-engine/issues) or [Discussions](https://github.com/Underline-1024/loom-engine/discussions). I'll do my best to respond.

### ⚙️ Configuration

1.  Configure the environment variables for your provider. For example:
    -   OpenAI: `OPENAI_API_KEY`, optionally `OPENAI_BASE_URL`
    -   Anthropic: `ANTHROPIC_API_KEY`, optionally `ANTHROPIC_BASE_URL`
    -   DeepSeek: `DEEPSEEK_API_KEY` (the official API endpoint is used automatically; no Base URL is needed)

2.  Download the pre-built binary for your platform from the [Releases page](https://github.com/Underline-1024/loom-engine/releases), extract it, and run the executable to enter the main menu.

    ![main menu](./assets/main_menu.png)

3.  Navigate to the Settings page and adjust the Provider and Model fields according to your setup. See the [Settings Guide](#settings-guide) for full details.

    ![settings](./assets/settings.png)

### 🎮 Usage

1.  **Main Menu**: Use `↑` `↓` to navigate options, `Enter` to confirm.

    ![main menu](./assets/main_menu.png)

2.  **Create Project**: On the Create page, use `Tab` to switch focus. Enter a project name, select a game mode, and fill in the prompt (world-building description or system instructions). Switch to the CONFIRM button and press `Enter` to start initialization.

    ![create](./assets/create.png)

3.  **Select Project**: After creation, you will be redirected to the Projects page. Use `↑` `↓` to select a project and `Enter` to enter it.

    ![projects](./assets/projects.png)

4.  **Select Save**: On the Saves page, choose a save file to load.

    ![saves](./assets/saves.png)

5.  **Enter Game**: The Gameplay page includes stat panels, inventory, dialogue history, and an input box. Use `Tab` to switch panel focus, `↑` `↓` to scroll lists or dialogue, and `←` `→` to view truncated text entries. Press `Enter` to activate the input box, type your action, and press `Enter` again to send. The model's narration is **streamed live**; press `Esc` or `Ctrl+C` while generating to cancel (the text already produced is kept).

    ![gameplay](./assets/gameplay.png)

6. **Save**: Before you exit the Gameplay page, remember to enter `/save` in the input box to save your progress! You can enter `/help` to view more commands.

## 🛠️ Local Development & Building from Source

```bash
# Clone the repository
git clone https://github.com/Underline-1024/loom-engine.git
cd loom-engine

# Build and run
cargo run
```

## ✨ Core Features

-   **Complete Stat System & Toolchain**: Built-in numeric stats, tag-based traits, and inventory system. The LLM can read and write game state in real time via a full suite of tool functions, rather than merely generating text.
-   **Natural Language Driven Interaction**: Players input arbitrary actions in natural language. The LLM automatically parses intent, advances the narrative, and synchronizes underlying stats and inventory state.
-   **Streaming Narration & Controllable Generation**: Narration is rendered token-by-token, with live tool-call status and elapsed time. Requests can be cancelled at any time; on failure, partial text is kept and a clear error is shown.
-   **Role-Aware Dialogue**: The Narrator streams narration only. NPC and character speech is recorded through the dedicated `add_dialogue(speaker, content)` tool as separate speaker-attributed entries instead of being mixed into narration.
-   **Broad Model Compatibility**: Natively supports OpenAI, Anthropic, Ollama, and any local or third-party platform compatible with the OpenAI / Anthropic API standard.

## 🔮 Future Plans

-   [x] Streaming output support
-   [ ] Plugin extension system
-   [ ] Local vector database integration

## 📋 Settings Guide

>   *Saved settings are applied to the current session immediately; no restart is required.*

| Field | Description |
| :--- | :--- |
| **Provider** | Model platform identifier, must be lowercase |
| **Enable Dynamic** | Toggle dynamic features. When enabled, dynamic tool calling is activated and the `Embedding Model` field becomes required. When disabled, static tool calling is used. This field is automatically ignored on platforms that do not support dynamic features. |
| **Model** | Name of the core narrative and reasoning model |
| **Embedding Model** | Name of the embedding model, only effective when dynamic features are enabled |
| **Max Tokens** | Maximum token limit per single response |
| **Max Turns** | Maximum interaction turns within a single model response (note: this refers to tool-calling/reasoning loops per response, NOT conversation history turns) |
| **System Prompt** | Global system instructions. The default prompt tells the model to read/verify state, update it via tools, and then narrate directly as streamed assistant text, which is more reliable than requiring narration through a tool. |

> **DeepSeek:** set Provider to `deepseek` and disable Dynamic. `deepseek-chat` supports tool calls directly. `deepseek-flash` and `deepseek-v4-pro` default to thinking mode; loom-engine automatically disables thinking mode for these models because rig-core 0.31 cannot replay their reasoning history for tool calls correctly. Tool calling remains available.

## ⌨️ Keyboard Shortcuts

| Shortcut | Function | Scope |
| :--- | :--- | :--- |
| `Enter` | Confirm selection / Activate input box / Send command | Global |
| `↑` / `↓` | Scroll lists or dialogue history | List & Dialogue panels |
| `←` / `→` | Horizontally scroll truncated text entries | Currently highlighted list item |
| `Tab` | Switch panel focus (Stats / Tags / Inventory / Dialogue) | Gameplay page |
| `Esc` | Return to previous screen / Exit application (on main menu); while editing, leaves the input box first; while generating, cancels generation | Global |
| `Ctrl+C` | Cancel the in-flight response (already streamed text is kept) | Gameplay page |
| `Home` / `End` | Jump to first list item / top or bottom of dialogue history (`End` resumes following output) | Gameplay page |
| `Alt+Enter` / `Ctrl+O` | Insert line break | Gameplay page |
| `Ctrl+R` | Refresh | Projects |
| `R` | Refresh | Saves page |
| `Ctrl+N` | New | Projects page |
| `Ctrl+D` | Delete | Projects page |
| `E` | Edit | Projects page |
| `Ctrl+S` | Save as new | Saves page |
| `N` | New save | Saves page |
| `E` | Edit note | Saves page |
| `D` | Delete save | Saves page |

## 📄 License

This project is open-sourced under the MIT License - see the [LICENSE](./LICENSE) file for details.
