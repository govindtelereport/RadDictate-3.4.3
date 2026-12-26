# Medical dictation regression reference

Run with Python 3:

```bash
python test-tools/medical_pipeline_reference.py
```

The model is a pure-Python simulation of the constrained medical-number and marker pipeline. It checks 15 baseline examples, 11 residual-defect examples, and additional source-consistency probes. Its capitalization model is intentionally limited; the native Rust unit tests are authoritative for the current first-letter modes and command profiles. It exits with a nonzero status if any reference assertion fails.
Passing it does not mean the Rust source compiled or the Tauri/Windows clipboard
path ran. Rust tests and Windows microphone/Word validation remain required.
