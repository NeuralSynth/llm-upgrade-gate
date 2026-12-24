# Security

**Report security problems privately,** using [this form](https://github.com/NeuralSynth/llm-upgrade-gate/security/advisories/new). Please do not open an issue. Never include real recordings or API keys.

Only the [latest release](https://github.com/NeuralSynth/llm-upgrade-gate/releases/latest) gets fixes.

Examples of what to report:

- The API key is printed or saved.
- Data is sent anywhere other than `--url`.
- A tool call from a response is executed.
- Text from a model or server can control the terminal.
- A reply or recording makes the program crash, hang or use far too much memory.

Recordings are not encrypted. They contain your prompts and responses, so store them as carefully as the originals.
