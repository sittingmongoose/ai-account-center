from foley import *

def swells(rng,d,pace=1.02,hp=162,lp=7320):
    x=allocate(d)
    a=capture('wave_01',.196,3.795,1,hp,lp)
    b=capture('wave_02',.052,2.521,1,hp,lp)
    for j in range(round(d*pace)):
        v=tape(b if j%2==0 else a,rng.uniform(.922,1.596)*pace)
        put(x,smooth(v,.464,.481),j/pace-.671+rng.uniform(-.34,.36),rng.uniform(.394,.919))
    return normalize(x)

def chain(rng,d):
    x=allocate(d)
    u=0
    y=hit('rattle1',1.288,347,5870)
    a=hit('clank1',1.76,385,5840)
    while u<d:
        p=rng.uniform(.738,1.319)
        put(x,tape(y if rng.uniform()<.84 else a,p),u,rng.uniform(.401,.792))
        u+=rng.uniform(.074,.132)
    return normalize(x)

def beams():
    rng=np.random.default_rng(743)
    def bed(name,x,f=.657,rms=.09):
        export('beams',name,overlap(x,f),True,rms)
    def cue(name,x,rms=.09):
        export('beams',name,echo(x,[(.058,.181),(.117,.129),(.169,.067),(.29,.038)]),False,rms)
    x=capture(702342,53.776,14.723,.863,38,983)
    y=capture(483355,12.44,13.64,1,53,757)
    put(x,smooth(y,1.146,1.367),1.637,.22)
    bed('harborDiesel',x,.91,.094)
    d=13.33
    x=swells(rng,d,1.252,235,6355)
    x+=.29*dapple(rng,d,1167,1.463,.584)
    put(x,smooth(capture(31574,11.346,9.218,1,78,1340),1.386,1.435),2.1,.251)
    bed('quaySlap',x,.842,.077)
    d=17.273
    x=capture(702342,48.65,d,1,385,4970)
    put(x,smooth(capture(482950,91.933,9.202,1,785,4554),.383,1.272),.851,.233)
    put(x,smooth(capture(31574,8.433,10.373,1,535,7264),.463,.514),5.772,.363)
    bed('yardRigging',x,.718,.083)
    x=swells(rng,10,1.459,154,8410)
    x+=.45*dapple(rng,10,3142,1.373,.54)
    x+=.387*capture(702342,20.279,10,1,58,270)
    bed('tugWake',x,.63,.099)
    x=allocate(2.571)
    horn=smooth(capture(482950,1.648,2.103,1.45,88,873),.076,.263)
    put(x,horn,0,.731)
    color=smooth(capture(882934,.251,1.859,1.541,87,1483),.074,.254)
    put(x,color,.096,.272)
    echo(x,[(.196,.184),(.366,.121),(.594,.079),(.843,.054)],97,1623)
    cue('horn',x,.104)
    d=5.38
    y=capture(702342,16.893,5.38,1,154,2194)
    put(y,capture(683807,.393,5.901,.741,129,2940)[:len(y)],0,.482)
    y+=.278*chain(rng,d)
    bed('winch',y,.52,.086)
    x=allocate(1.247)
    put(x,smooth(capture(702342,94.7,1.177,1.08,55,4352),.004,.164),0,.725)
    put(x,hit('clank1',.591,62,4450),.026,.948)
    put(x,strike('earth',44,.543),.024,1.142)
    put(x,smooth(chain(rng,.562),.016,.383),.043,.315)
    put(x,modes([(88,.924),(173,.651),(313,.314),(858,.139)],.149,.731),.032,.771)
    cue('container',x,.091)

if __name__=='__main__':beams()
