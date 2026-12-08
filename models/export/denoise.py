"""Noise removal models -> ONNX.

SCUNet (Apache 2.0, Kai Zhang): blind removal of real camera noise, grain and
JPEG artefacts. Its window attention fixes the picture size, so it is
exported for one 256x256 tile and the app tiles larger pictures.

DRUNet (MIT, Kai Zhang, from KAIR): a plain convolutional denoiser that is
told how strong the noise is (a fourth input channel holding sigma / 255),
which is what makes Light / Standard / Strong possible. Any size that is a
multiple of 8."""
import sys, types
import torch
from common import export, load_module, load_weights


def scunet():
    # The definition imports a profiling tool it only uses in its own demo.
    arch = load_module("network_scunet.py", replace=[
        ("from thop import profile\n", ""),
        ("from timm.models.layers import trunc_normal_, DropPath", "from timm.layers import trunc_normal_, DropPath"),
    ])
    net = arch.SCUNet(in_nc=3, config=[4, 4, 4, 4, 4, 4, 4], dim=64)
    net.load_state_dict(load_weights("scunet_color_real_psnr.pth"), strict=True)
    torch.manual_seed(0)
    export(net, torch.rand(1, 3, 256, 256), "scunet-color-real-psnr-256.onnx", dynamic_hw=False)


def drunet():
    models = types.ModuleType("models")
    models.__path__ = []
    sys.modules["models"] = models
    models.basicblock = load_module("basicblock.py")
    sys.modules["models.basicblock"] = models.basicblock
    arch = load_module("network_unet.py")
    net = arch.UNetRes(in_nc=4, out_nc=3, nc=[64, 128, 256, 512], nb=4, act_mode="R",
                       downsample_mode="strideconv", upsample_mode="convtranspose", bias=False)
    net.load_state_dict(load_weights("drunet_color.pth"), strict=True)
    torch.manual_seed(0)
    export(net, torch.rand(1, 4, 64, 64), "drunet-color.onnx")


if __name__ == "__main__":
    which = sys.argv[1:] or ["scunet", "drunet"]
    if "scunet" in which:
        scunet()
    if "drunet" in which:
        drunet()
