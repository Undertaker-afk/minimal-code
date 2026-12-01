using MiniSql.Catalog.Schema;
using MiniSql.Core;

namespace MiniSql.Catalog.Tests;

public class SchemaTypesTests
{
    [Fact]
    public void ColumnDef_DefaultsAndProperties()
    {
        var col = new ColumnDef("Id", "INTEGER", isPrimaryKey: true);
        Assert.Equal("Id", col.Name);
        Assert.Equal("INTEGER", col.DeclaredTypeName);
        Assert.Equal(TypeAffinity.Integer, col.Affinity);
        Assert.True(col.IsPrimaryKey);
        Assert.True(col.NotNull); // PK implies NOT NULL
        Assert.False(col.IsAutoIncrement);
        Assert.False(col.IsUnique);
        Assert.False(col.HasDefault);
        Assert.Null(col.DefaultValue);
        Assert.Equal(CatalogCollation.Binary, col.Collation);
        Assert.Null(col.Check);
        Assert.Null(col.ForeignKey);
    }

    [Fact]
    public void ColumnDef_AutoIncrementRequiresPrimaryKey()
    {
        var ex = Assert.Throws<ArgumentException>(() => new ColumnDef("Id", "INTEGER", isAutoIncrement: true));
        Assert.Contains("AUTOINCREMENT", ex.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void ColumnDef_Clone_CopiesValues()
    {
        var check = new CheckConstraint("Id > 0", "ck_id");
        var fk = new ForeignKeyConstraint(["Id"], "Other");
        var col = new ColumnDef("Id", "INT", notNull: true, isPrimaryKey: true, isAutoIncrement: true,
            isUnique: true, hasDefault: true, defaultValue: SqlValue.FromInteger(1),
            collation: CatalogCollation.NoCase, check: check, foreignKey: fk);

        var clone = col.Clone();
        Assert.Equal(col.Name, clone.Name);
        Assert.Equal(col.DeclaredTypeName, clone.DeclaredTypeName);
        Assert.Equal(col.Affinity, clone.Affinity);
        Assert.Equal(col.NotNull, clone.NotNull);
        Assert.Equal(col.IsPrimaryKey, clone.IsPrimaryKey);
        Assert.Equal(col.IsAutoIncrement, clone.IsAutoIncrement);
        Assert.Equal(col.IsUnique, clone.IsUnique);
        Assert.Equal(col.HasDefault, clone.HasDefault);
        Assert.Equal(col.DefaultValue, clone.DefaultValue);
        Assert.Equal(col.Collation, clone.Collation);
        Assert.Same(col.Check, clone.Check);
        Assert.Same(col.ForeignKey, clone.ForeignKey);
    }

    [Fact]
    public void ColumnDef_ToString()
    {
        var col = new ColumnDef("Name", "TEXT");
        Assert.Equal("Name TEXT", col.ToString());
        Assert.Equal("X BLOB", new ColumnDef("X").ToString());
    }

    [Fact]
    public void CheckConstraint_ParsesAndToString()
    {
        var ck = new CheckConstraint("x > 0");
        Assert.Equal("x > 0", ck.ExpressionText);
        Assert.Null(ck.Name);
        Assert.Equal("CHECK(x > 0)", ck.ToString());
        Assert.NotNull(ck.Expression);

        var named = new CheckConstraint("y < 10", "ck_y");
        Assert.Equal("ck_y", named.Name);
        Assert.Equal("CONSTRAINT ck_y CHECK(y < 10)", named.ToString());
    }

    [Fact]
    public void CheckConstraint_RejectsEmpty()
    {
        Assert.ThrowsAny<ArgumentException>(() => new CheckConstraint(""));
        Assert.ThrowsAny<ArgumentException>(() => new CheckConstraint("   "));
    }

    [Fact]
    public void ForeignKeyConstraint_Defaults()
    {
        var fk = new ForeignKeyConstraint(["ChildId"], "Parent", ["Id"]);
        Assert.Null(fk.Name);
        Assert.Equal(["ChildId"], fk.Columns);
        Assert.Equal("Parent", fk.ParentTable);
        Assert.Equal(["Id"], fk.ParentColumns);
        Assert.Equal(ForeignKeyAction.NoAction, fk.OnDelete);
        Assert.Equal(ForeignKeyAction.NoAction, fk.OnUpdate);
        Assert.Contains("FOREIGN KEY(ChildId) REFERENCES Parent", fk.ToString());
    }

    [Fact]
    public void ForeignKeyConstraint_RequiresColumnsAndParent()
    {
        Assert.ThrowsAny<ArgumentException>(() => new ForeignKeyConstraint([], "P"));
        Assert.ThrowsAny<ArgumentException>(() => new ForeignKeyConstraint(["a"], ""));
    }

    [Fact]
    public void ForeignKeyConstraint_ActionsAndName()
    {
        var fk = new ForeignKeyConstraint(["a", "b"], "P", ["pa", "pb"],
            ForeignKeyAction.Cascade, ForeignKeyAction.SetNull, "fk_ab");
        Assert.Equal("fk_ab", fk.Name);
        Assert.Equal(ForeignKeyAction.Cascade, fk.OnDelete);
        Assert.Equal(ForeignKeyAction.SetNull, fk.OnUpdate);
        Assert.Equal(["a", "b"], fk.Columns);
        Assert.Equal(["pa", "pb"], fk.ParentColumns);
    }

    [Fact]
    public void IndexColumn_ToStringAndProps()
    {
        var ic = new IndexColumn("Col", SortOrder.Desc, CatalogCollation.NoCase);
        Assert.Equal("Col", ic.ColumnName);
        Assert.Equal(SortOrder.Desc, ic.Order);
        Assert.Equal(CatalogCollation.NoCase, ic.Collation);
        Assert.Equal("Col COLLATE NoCase Desc", ic.ToString());
        Assert.Equal("A Asc", new IndexColumn("A").ToString());
    }

    [Fact]
    public void IndexDef_PropertiesCloneAndToString()
    {
        var idx = new IndexDef("IX_T_A", "T", [new IndexColumn("A", SortOrder.Desc)], isUnique: true, isImplicit: false, whereExpression: "A > 0");
        Assert.Equal("IX_T_A", idx.Name);
        Assert.Equal("T", idx.TableName);
        Assert.True(idx.IsUnique);
        Assert.False(idx.IsImplicit);
        Assert.Equal("A > 0", idx.WhereExpression);
        Assert.Single(idx.Columns);
        Assert.Contains("UNIQUE INDEX IX_T_A ON T(A)", idx.ToString());

        var clone = idx.Clone();
        Assert.Equal(idx.Name, clone.Name);
        Assert.Equal(idx.TableName, clone.TableName);
        Assert.Equal(idx.IsUnique, clone.IsUnique);
        Assert.Equal(idx.WhereExpression, clone.WhereExpression);
        Assert.NotSame(idx.Columns, clone.Columns);
        Assert.Equal("A", clone.Columns[0].ColumnName);
    }

    [Fact]
    public void IndexDef_Validation()
    {
        Assert.ThrowsAny<ArgumentException>(() => new IndexDef("", "T", [new IndexColumn("A")]));
        Assert.ThrowsAny<ArgumentException>(() => new IndexDef("IX", "", [new IndexColumn("A")]));
        Assert.ThrowsAny<ArgumentException>(() => new IndexDef("IX", "T", []));
    }

    [Fact]
    public void ViewDef_CloneAndProperties()
    {
        var v = new ViewDef("V", "SELECT A, B FROM T", ["A", "B"]);
        Assert.Equal("V", v.Name);
        Assert.Equal("SELECT A, B FROM T", v.Sql);
        Assert.Equal(["A", "B"], v.ColumnNames);
        Assert.Equal("VIEW V AS SELECT A, B FROM T", v.ToString());

        var clone = v.Clone();
        Assert.Equal(v.Name, clone.Name);
        Assert.Equal(v.Sql, clone.Sql);
        Assert.Equal(v.ColumnNames, clone.ColumnNames);
        Assert.NotSame(v.ColumnNames, clone.ColumnNames);
    }

    [Fact]
    public void ViewDef_EmptyColumnsDefaultsToEmpty()
    {
        var v = new ViewDef("V", "SELECT 1");
        Assert.Empty(v.ColumnNames);
    }

    [Fact]
    public void TriggerDef_CloneAndProperties()
    {
        var t = new TriggerDef("TR", "T", TriggerTiming.After, TriggerEvent.Update, "BEGIN SELECT 1; END", ["A"], true, "OLD.A <> NEW.A");
        Assert.Equal("TR", t.Name);
        Assert.Equal("T", t.TableName);
        Assert.Equal(TriggerTiming.After, t.Timing);
        Assert.Equal(TriggerEvent.Update, t.Event);
        Assert.Equal("BEGIN SELECT 1; END", t.BodySql);
        Assert.Equal(["A"], t.UpdateColumns);
        Assert.True(t.ForEachRow);
        Assert.Equal("OLD.A <> NEW.A", t.WhenExpression);
        Assert.Contains("TRIGGER TR After Update ON T", t.ToString());

        var clone = t.Clone();
        Assert.Equal(t.Name, clone.Name);
        Assert.Equal(t.TableName, clone.TableName);
        Assert.Equal(t.Timing, clone.Timing);
        Assert.Equal(t.Event, clone.Event);
        Assert.Equal(t.BodySql, clone.BodySql);
        Assert.Equal(t.UpdateColumns, clone.UpdateColumns);
        Assert.Equal(t.ForEachRow, clone.ForEachRow);
        Assert.Equal(t.WhenExpression, clone.WhenExpression);
        Assert.NotSame(t.UpdateColumns, clone.UpdateColumns);
    }

    [Fact]
    public void EnumValues_AreStable()
    {
        Assert.Equal(0, (byte)SortOrder.Asc);
        Assert.Equal(1, (byte)SortOrder.Desc);
        Assert.Equal(0, (byte)ForeignKeyAction.NoAction);
        Assert.Equal(4, (byte)ForeignKeyAction.SetDefault);
        Assert.Equal(0, (byte)CatalogCollation.Binary);
        Assert.Equal(2, (byte)CatalogCollation.RTrim);
        Assert.Equal(0, (byte)TriggerTiming.Before);
        Assert.Equal(2, (byte)TriggerTiming.InsteadOf);
        Assert.Equal(0, (byte)TriggerEvent.Insert);
        Assert.Equal(1, (byte)TriggerEvent.Update);
        Assert.Equal(2, (byte)TriggerEvent.Delete);
    }
}
