using MiniSql.Core;
using MiniSql.Storage.Api;
using Xunit;

namespace MiniSql.Storage.Tests;

public class Hidden10
{
    private static (MemoryStream ms, uint root) Create(int? pageSize, int rows)
    {
        var ms = new MemoryStream();
        using (var eng = new StorageEngine(ms, leaveOpen: true, pageSize: pageSize))
        {
            var tree = eng.CreateTableBTree();
            for (int i = 1; i <= rows; i++) tree.Insert(i, new byte[] { (byte)i, 0xAB, (byte)(i * 3) });
            eng.Flush();
            return (ms, tree.RootPageId);
        }
    }

    [Theory]
    [InlineData(512)]
    [InlineData(1024)]
    [InlineData(4096)]
    [InlineData(8192)]
    [InlineData(16384)]
    public void Reopen_UsesPageSizeFromHeader(int pageSize)
    {
        var (ms, root) = Create(pageSize, 5);
        using var reopened = new StorageEngine(ms, leaveOpen: true);
        Assert.Equal(pageSize, reopened.PageSize);
        var tree = reopened.OpenTableBTree(root);
        for (int i = 1; i <= 5; i++)
            Assert.Equal(new byte[] { (byte)i, 0xAB, (byte)(i * 3) }, tree.Find(i));
        Assert.Equal(5, tree.Scan().Count());
    }

    [Fact]
    public void Reopen_SmallPageFile_ShorterThanDefaultPage()
    {
        var (ms, _) = Create(512, 0);
        Assert.True(ms.Length < 4096);
        using var reopened = new StorageEngine(ms, leaveOpen: true);
        Assert.Equal(512, reopened.PageSize);
    }

    [Fact]
    public void Reopen_CorruptPageSizeField_IsCorrupt()
    {
        var (ms, _) = Create(1024, 1);
        var bytes = ms.ToArray();
        bytes[8 + 4] = 0x34; bytes[8 + 5] = 0x12; // page size 0x1234: not a power of two
        using var bad = new MemoryStream(bytes);
        var ex = Assert.Throws<DbException>(() => new StorageEngine(bad, leaveOpen: true));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }
}
