import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { RETRY } from './protocol';
import { createScreen } from './screen';

/** The browser's end of a connection, moved along by hand. */
class FakePeer extends EventTarget {
  iceGatheringState = 'new';
  connectionState = 'new';
  remote = '';
  localDescription: { sdp: string } | null = null;
  closed = false;
  async setRemoteDescription({ sdp }: { sdp: string }) {
    this.remote = sdp;
  }
  async setLocalDescription() {
    this.localDescription = { sdp: `answer to ${this.remote}` };
  }
  close() {
    this.closed = true;
  }
  gathered() {
    this.iceGatheringState = 'complete';
    this.dispatchEvent(new Event('icegatheringstatechange'));
  }
  state(to: string) {
    this.connectionState = to;
    this.dispatchEvent(new Event('connectionstatechange'));
  }
  track() {
    const receiver = { jitterBufferTarget: null };
    this.dispatchEvent(Object.assign(new Event('track'), { track: {}, receiver }));
    return receiver;
  }
}

class FakeVideo extends EventTarget {
  hidden = true;
  srcObject: unknown = null;
  videoWidth = 0;
  play = vi.fn(async () => {});
}

let video: FakeVideo;
let peers: FakePeer[];
let sent: string[];
let screen: ReturnType<typeof createScreen>;
const settled = () => vi.advanceTimersByTimeAsync(0);
const answers = () => sent.map((text) => JSON.parse(text)).filter((m) => m.type === 'answer');

function size(width: number) {
  video.videoWidth = width;
  video.dispatchEvent(new Event('resize'));
}

/** Up to the first picture. */
async function playing(id = 1) {
  void screen.offer({ id, sdp: 'v=0' });
  await settled();
  const peer = peers.at(-1)!;
  peer.gathered();
  peer.track();
  await settled();
  size(1920);
  return peer;
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal('MediaStream', class {});
  video = new FakeVideo();
  peers = [];
  sent = [];
  const connect = () => {
    peers.push(new FakePeer());
    return peers.at(-1) as unknown as RTCPeerConnection;
  };
  screen = createScreen(video as unknown as HTMLVideoElement, (text) => sent.push(text), connect);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('answers with the id of the offer once its addresses are known', async () => {
  void screen.offer({ id: 7, sdp: 'v=0' });
  await settled();
  expect(sent).toEqual([]);
  peers[0]!.gathered();
  await settled();
  expect(answers()).toEqual([{ type: 'answer', id: 7, sdp: 'answer to v=0' }]);
});

it('waits for addresses no longer than 1.5 seconds', async () => {
  void screen.offer({ id: 7, sdp: 'v=0' });
  await vi.advanceTimersByTimeAsync(1499);
  expect(sent).toEqual([]);
  await vi.advanceTimersByTimeAsync(1);
  expect(answers()).toHaveLength(1);
});

it('shows nothing before the first picture, and asks for no waiting', async () => {
  void screen.offer({ id: 1, sdp: 'v=0' });
  await settled();
  const receiver = peers[0]!.track();
  expect(receiver.jitterBufferTarget).toBe(0);
  expect(video.srcObject).not.toBeNull();
  size(0);
  expect(video.hidden).toBe(true);
  size(1920);
  expect(video.hidden).toBe(false);
});

it('leaves no picture behind when turned off', async () => {
  const peer = await playing();
  screen.stop();
  expect(peer.closed).toBe(true);
  expect(video.srcObject).toBeNull();
  expect(video.hidden).toBe(true);
});

it('says nothing more about an offer that is no longer wanted', async () => {
  void screen.offer({ id: 1, sdp: 'v=0' });
  await settled();
  screen.stop();
  peers[0]!.gathered();
  await vi.advanceTimersByTimeAsync(2000);
  expect(sent).toEqual([]);
  peers[0]!.track();
  peers[0]!.state('failed');
  expect(video.srcObject).toBeNull();
  expect(sent).toEqual([]);
});

it('replaces the last video by that of a new offer', async () => {
  const first = await playing(1);
  void screen.offer({ id: 2, sdp: 'v=0' });
  await settled();
  expect(first.closed).toBe(true);
  expect(video.hidden).toBe(true);
  peers[1]!.gathered();
  await settled();
  expect(answers().map((m) => m.id)).toEqual([1, 2]);
});

it.each(['failed', 'disconnected'])('hides and asks once for another when %s', async (state) => {
  const peer = await playing();
  sent = [];
  peer.state(state);
  peer.state('failed');
  expect(video.hidden).toBe(true);
  expect(peer.closed).toBe(true);
  expect(sent).toEqual([RETRY]);
});

it('plays at the next touch if the browser would not on its own', async () => {
  video.play.mockRejectedValueOnce(new Error('not allowed'));
  await playing();
  expect(video.play).toHaveBeenCalledTimes(1);
  screen.touched();
  expect(video.play).toHaveBeenCalledTimes(2);
  await settled();
  screen.touched();
  expect(video.play).toHaveBeenCalledTimes(2);
});

it.each(['setRemoteDescription', 'setLocalDescription'] as const)(
  'gives up quietly when the browser refuses in %s',
  async (step) => {
    vi.spyOn(FakePeer.prototype, step).mockRejectedValueOnce(new Error('no'));
    await expect(screen.offer({ id: 1, sdp: 'v=0' })).resolves.toBeUndefined();
    await vi.advanceTimersByTimeAsync(2000);
    expect(sent).toEqual([]);
  },
);
