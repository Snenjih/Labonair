import sys
from PIL import Image, ImageDraw, ImageFilter, ImageChops
src=Image.open(sys.argv[1]).convert("RGBA")
bg=Image.new("RGBA",src.size,(0,0,0,255)); bg.alpha_composite(src); src=bg
S=4; N=1024; B=824
m=Image.new("L",(B*S,B*S),0); px=m.load()
import numpy as np
y,x=np.mgrid[0:B*S,0:B*S]; c=(B*S-1)/2
a=(np.abs(x-c)/(c))**5+(np.abs(y-c)/(c))**5
m=Image.fromarray(((a<=1)*255).astype("uint8")).resize((B,B),Image.LANCZOS)
art=src.resize((B,B),Image.LANCZOS); art.putalpha(m)
out=Image.new("RGBA",(N,N),(0,0,0,0)); o=(N-B)//2
sh=Image.new("RGBA",(N,N),(0,0,0,0)); s=Image.new("L",(N,N),0); s.paste(m.point(lambda v:v*0.5),(o,o+12))
sh.putalpha(s.filter(ImageFilter.GaussianBlur(14)))
out.alpha_composite(sh); out.alpha_composite(art,(o,o)); out.save(sys.argv[2])
