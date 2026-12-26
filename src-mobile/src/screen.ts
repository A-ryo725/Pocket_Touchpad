import { RETRY, encodeAnswer, type Offer } from './protocol';

/** Addresses on the local network are known at once, unless something is odd. */
const GATHERING_MS = 1500;

/** Not in every browser's types. */
type Receiver = RTCRtpReceiver & { jitterBufferTarget?: number | null };

/**
 * Shows the video the PC offers. `send` takes the texts for the PC, which
 * offers again whenever it starts over.
 */
export function createScreen(
  video: HTMLVideoElement,
  send: (text: string) => void,
  connect: () => RTCPeerConnection = () => new RTCPeerConnection(),
) {
  let current: RTCPeerConnection | null = null;
  /** The browser would not play it without a touch. */
  let refused = false;

  /** Nothing of the last picture stays. */
  function stop() {
    current?.close();
    current = null;
    refused = false;
    video.hidden = true;
    video.srcObject = null;
  }

  function play() {
    refused = false;
    video.play().catch(() => {
      refused = true;
    });
  }

  video.addEventListener('resize', () => {
    if (current && video.videoWidth > 0) video.hidden = false;
  });

  async function offer({ id, sdp }: Offer) {
    stop();
    try {
      const peer = connect();
      current = peer;
      peer.addEventListener('track', ({ track, receiver }) => {
        if (peer !== current) return;
        // As little waiting as the browser finds safe.
        if ('jitterBufferTarget' in receiver) (receiver as Receiver).jitterBufferTarget = 0;
        video.srcObject = new MediaStream([track]);
        play();
      });
      peer.addEventListener('connectionstatechange', () => {
        if (peer !== current || !['failed', 'disconnected'].includes(peer.connectionState)) return;
        stop();
        send(RETRY);
      });
      await peer.setRemoteDescription({ type: 'offer', sdp });
      await peer.setLocalDescription();
      await gathered(peer);
      if (peer === current) send(encodeAnswer(id, peer.localDescription!.sdp));
    } catch {
      // No video here. The PC says so, as it gets no answer.
    }
  }

  return {
    offer,
    stop,
    /** A touch, which is what lets a browser play. */
    touched() {
      if (refused) play();
    },
  };
}

function gathered(peer: RTCPeerConnection): Promise<void> {
  return new Promise((done) => {
    const check = () => peer.iceGatheringState === 'complete' && done();
    peer.addEventListener('icegatheringstatechange', check);
    setTimeout(done, GATHERING_MS);
    check();
  });
}
