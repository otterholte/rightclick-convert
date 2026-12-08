"""GFPGAN v1.4 (Apache 2.0, Tencent ARC) -> ONNX.

Uses the "clean" network (no custom CUDA code) from the GFPGAN repository.
The random detail noise is switched off, so the same face always gives the
same result. Input and output: one aligned 512x512 face, RGB in -1..1."""
import torch
from torch import nn
from common import export, load_module, load_weights

REGISTRY_STUB = "class ARCH_REGISTRY:\n    @staticmethod\n    def register():\n        return lambda cls: cls\n"


class Wrapper(nn.Module):
    def __init__(self, net):
        super().__init__()
        self.net = net

    def forward(self, x):
        return self.net(x, return_rgb=False, randomize_noise=False)[0]


def main():
    load_module("stylegan2_clean_arch.py", replace=[
        ("from basicsr.archs.arch_util import default_init_weights\n", "def default_init_weights(*a, **k):\n    pass\n"),
        ("from basicsr.utils.registry import ARCH_REGISTRY\n", REGISTRY_STUB),
    ])
    arch = load_module("gfpganv1_clean_arch.py", replace=[
        ("from basicsr.utils.registry import ARCH_REGISTRY\n", REGISTRY_STUB),
        ("from .stylegan2_clean_arch import", "from stylegan2_clean_arch import"),
    ])
    net = arch.GFPGANv1Clean(out_size=512, num_style_feat=512, channel_multiplier=2, decoder_load_path=None,
                             fix_decoder=False, num_mlp=8, input_is_latent=True, different_w=True, narrow=1, sft_half=True)
    net.load_state_dict(load_weights("GFPGANv1.4.pth", "params_ema"), strict=True)
    torch.manual_seed(0)
    export(Wrapper(net), torch.rand(1, 3, 512, 512) * 2 - 1, "gfpgan-v1.4.onnx", dynamic_hw=False)


if __name__ == "__main__":
    main()
