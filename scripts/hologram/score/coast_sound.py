from foley import *
from harbor_sound import swells

def heat():
    rng=np.random.default_rng(535)
    def bed(name,x,f=.634,rms=.089):
        export('heat',name,overlap(x,f),True,rms)
    d=17.491
    x=swells(rng,d,.805,43,985)
    x+=.731*swells(rng,d,.629,51,493)
    bed('oceanTrough',x,1.542,.099)
    d=13.63
    x=swells(rng,d,.926,513,6690)
    x+=.339*grit(rng,d,2526,728,6470,.016,.637)
    x+=.194*dapple(rng,d,2331,.97,.39)
    bed('shingleWash',x,.728,.084)
    d=16.23
    x=swells(rng,d,1.142,1770,12800)
    put(x,swells(rng,d,1.423,643,6170),0,.417)
    x+=.279*dapple(rng,d,3513,.648,.239)
    bed('saltSpindrift',x,.718,.068)
    y=capture('wave_01',1.352,1.343,.91,51,11400)
    x=capture('wave_02',.938,1.273,.793,47,6270)
    x+=.77*loop(overlap(y,.224),len(x)/rate)
    bed('breakerCrash',x,.218,.118)
    d=8.474
    x=swells(rng,d,1.742,734,12050)
    x+=.379*dapple(rng,d,2161,1.361,.746)
    bed('brineFoam',x,.839,.084)
    d=12.79
    x=capture(483355,27.012,d,1,74,3960)
    put(x,smooth(capture(31574,6.292,7.88,.974,185,6260),.478,.879),2.22,.373)
    x+=.436*swells(rng,d,1.553,312,8240)
    bed('pilotHull',x,.796,.092)
    x=allocate(.628)
    put(x,hit('mechanical1',1.741,207,8190),.003,.581)
    put(x,hit('squeakyclick1',1.196,173,7190),.056,.69)
    put(x,modes([(589,1),(1175,.64),(2461,.42),(3618,.218)],.131,.466),.032,1.024)
    put(x,strike('vibes',74,.278),.033,.319)
    echo(x,[(.019,.221),(.052,.169),(.081,.092)])
    export('heat','escapement',x,False,.082)

if __name__=='__main__':heat()
