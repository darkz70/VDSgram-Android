package org.telegram.tgnet;

import java.io.ByteArrayOutputStream;

/**
 * Writes a TL object into a byte array for the VDSgram engine.
 *
 * <p>The client normally serializes into a {@link NativeByteBuffer}, which is
 * memory of the native engine. The Rust engine needs the same bytes in Java,
 * so this class implements the client's serialization contract directly. The
 * format is Telegram's: little-endian integers, TL strings and byte arrays
 * with length prefixes and 4-byte padding.
 */
public final class EngineSerializer extends AbstractSerializedData {
    private final ByteArrayOutputStream out;

    public EngineSerializer(int expectedSize) {
        out = new ByteArrayOutputStream(Math.max(expectedSize, 32));
    }

    public byte[] toByteArray() {
        return out.toByteArray();
    }

    @Override public void writeInt32(int x) {
        out.write(x & 0xff);
        out.write((x >> 8) & 0xff);
        out.write((x >> 16) & 0xff);
        out.write((x >> 24) & 0xff);
    }

    @Override public void writeInt64(long x) {
        for (int i = 0; i < 8; i++) {
            out.write((int) ((x >> (8 * i)) & 0xff));
        }
    }

    @Override public void writeBool(boolean value) {
        writeInt32(value ? 0x997275b5 : 0xbc799737);
    }

    @Override public void writeBytes(byte[] b) {
        out.write(b, 0, b.length);
    }

    @Override public void writeBytes(byte[] b, int offset, int count) {
        out.write(b, offset, count);
    }

    @Override public void writeByte(int i) {
        out.write(i);
    }

    @Override public void writeByte(byte b) {
        out.write(b);
    }

    @Override public void writeString(String s) {
        try {
            writeStringBytes(s.getBytes("UTF-8"));
        } catch (java.io.UnsupportedEncodingException impossible) {
            throw new IllegalStateException(impossible);
        }
    }

    @Override public void writeByteArray(byte[] b, int offset, int count) {
        byte[] copy = b;
        if (offset != 0 || count != b.length) {
            copy = new byte[count];
            System.arraycopy(b, offset, copy, 0, count);
        }
        writeStringBytes(copy);
    }

    @Override public void writeByteArray(byte[] b) {
        writeStringBytes(b);
    }

    @Override public void writeDouble(double value) {
        writeInt64(Double.doubleToLongBits(value));
    }

    @Override public void writeByteBuffer(NativeByteBuffer buffer) {
        out.write(buffer.buffer.array(), buffer.buffer.arrayOffset() + buffer.position(), buffer.limit() - buffer.position());
    }

    @Override public void writeFloat(float value) {
        writeInt32(Float.floatToIntBits(value));
    }

    private void writeStringBytes(byte[] bytes) {
        int length = bytes.length;
        if (length < 254) {
            out.write(length);
            out.write(bytes, 0, length);
            int padding = (length + 1) % 4;
            if (padding != 0) {
                writeZeros(4 - padding);
            }
        } else {
            out.write(254);
            out.write(length & 0xff);
            out.write((length >> 8) & 0xff);
            out.write((length >> 16) & 0xff);
            out.write(bytes, 0, length);
            int padding = length % 4;
            if (padding != 0) {
                writeZeros(4 - padding);
            }
        }
    }

    private void writeZeros(int count) {
        for (int i = 0; i < count; i++) out.write(0);
    }

    // Reading is never used: the class only serializes requests.

    @Override public int readInt32(boolean exception) { return 0; }
    @Override public boolean readBool(boolean exception) { return false; }
    @Override public long readInt64(boolean exception) { return 0; }
    @Override public byte readByte(boolean exception) { return 0; }
    @Override public void readBytes(byte[] b, boolean exception) { }
    @Override public byte[] readData(int count, boolean exception) { return new byte[0]; }
    @Override public String readString(boolean exception) { return ""; }
    @Override public byte[] readByteArray(boolean exception) { return new byte[0]; }
    @Override public float readFloat(boolean exception) { return 0; }
    @Override public NativeByteBuffer readByteBuffer(boolean exception) { return null; }
    @Override public double readDouble(boolean exception) { return 0; }

    @Override public int length() {
        return out.size();
    }

    @Override public void skip(int count) { }
    @Override public int getPosition() { return out.size(); }
    @Override public int remaining() { return 0; }
}
