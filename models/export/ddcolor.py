"""DDColor (Apache 2.0, DAMO Academy / piddnad) -> ONNX, for Colorize Black & White.

Uses the inference copy of the network in the DDColor repository
(ddcolor/model.py) with the authors' ModelScope weights (ConvNeXt-L, the
model they recommend for photos). The same weights are on Hugging Face
(piddnad/ddcolor_modelscope).

Input: 1x3x512x512, the grey version of the photo as RGB in 0..1 (the L
channel of the photo in Lab with a and b set to 0, turned back into RGB).
Output: 1x2x512x512, the a and b channels of Lab (CIE units). The app puts
them, enlarged to the photo's size, together with the photo's own L channel."""
import torch
from common import export, load_module, load_weights


def main():
    for name in ("ddcolor_unet.py", "ddcolor_convnext.py", "ddcolor_transformer_utils.py", "ddcolor_position_encoding.py"):
        load_module(name)
    arch = load_module("ddcolor_model.py", replace=[
        ("from basicsr.archs.ddcolor_arch_utils.unet import", "from ddcolor_unet import"),
        ("from basicsr.archs.ddcolor_arch_utils.convnext import", "from ddcolor_convnext import"),
        ("from basicsr.archs.ddcolor_arch_utils.transformer_utils import", "from ddcolor_transformer_utils import"),
        ("from basicsr.archs.ddcolor_arch_utils.position_encoding import", "from ddcolor_position_encoding import"),
    ])
    torch.manual_seed(0)
    net = arch.DDColor(encoder_name="convnext-l", decoder_name="MultiScaleColorDecoder", input_size=[512, 512],
                       num_output_channels=2, last_norm="Spectral", do_normalize=False,
                       num_queries=100, num_scales=3, dec_layers=9)
    state = load_weights("ddcolor_modelscope.pt")
    if "params" in state:
        state = state["params"]
    # The ConvNeXt encoder's ImageNet classifier: in the checkpoint, never used.
    for k in ("encoder.arch.head_cls.weight", "encoder.arch.head_cls.bias"):
        state.pop(k, None)
    net.load_state_dict(state, strict=True)
    grey = torch.rand(1, 1, 512, 512).expand(1, 3, 512, 512).contiguous()
    export(net, grey, "ddcolor.onnx", dynamic_hw=False)


if __name__ == "__main__":
    main()
