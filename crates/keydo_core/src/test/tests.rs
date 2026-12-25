use super::*;

#[test]
fn print_single() {
    assert_eq!((String::from("hello"), Selection::single(1, 0)), print("#[|h]#ello"));
    assert_eq!((String::from("hello"), Selection::single(0, 1)), print("#[h|]#ello"));
    assert_eq!((String::from("hello"), Selection::single(4, 0)), print("#[|hell]#o"));
    assert_eq!((String::from("hello"), Selection::single(0, 4)), print("#[hell|]#o"));
    assert_eq!((String::from("hello"), Selection::single(5, 0)), print("#[|hello]#"));
    assert_eq!((String::from("hello"), Selection::single(0, 5)), print("#[hello|]#"));
}

#[test]
fn print_multi() {
    assert_eq!(
        (
            String::from("hello"),
            Selection::new(SmallVec::from_slice(&[Range::new(1, 0), Range::new(5, 4)]), 0)
        ),
        print("#[|h]#ell#(|o)#")
    );
    assert_eq!(
        (
            String::from("hello"),
            Selection::new(SmallVec::from_slice(&[Range::new(0, 1), Range::new(4, 5)]), 0)
        ),
        print("#[h|]#ell#(o|)#")
    );
    assert_eq!(
        (
            String::from("hello"),
            Selection::new(SmallVec::from_slice(&[Range::new(2, 0), Range::new(5, 3)]), 0)
        ),
        print("#[|he]#l#(|lo)#")
    );
    assert_eq!(
        (
            String::from("hello\r\nhello\r\nhello\r\n"),
            Selection::new(
                SmallVec::from_slice(&[Range::new(7, 5), Range::new(21, 19), Range::new(14, 12)]),
                0
            )
        ),
        print("hello#[|\r\n]#hello#(|\r\n)#hello#(|\r\n)#")
    );
}

#[test]
fn print_multi_byte_code_point() {
    assert_eq!((String::from("„“"), Selection::single(1, 0)), print("#[|„]#“"));
    assert_eq!((String::from("„“"), Selection::single(2, 1)), print("„#[|“]#"));
    assert_eq!((String::from("„“"), Selection::single(0, 1)), print("#[„|]#“"));
    assert_eq!((String::from("„“"), Selection::single(1, 2)), print("„#[“|]#"));
    assert_eq!(
        (String::from("they said „hello“"), Selection::single(11, 10)),
        print("they said #[|„]#hello“")
    );
}

#[test]
fn print_multi_code_point_grapheme() {
    assert_eq!(
        (String::from("hello 👨‍👩‍👧‍👦 goodbye"), Selection::single(13, 6)),
        print("hello #[|👨‍👩‍👧‍👦]# goodbye")
    );
}

#[test]
fn plain_single() {
    assert_eq!("#[|h]#ello", plain("hello", &Selection::single(1, 0)));
    assert_eq!("#[h|]#ello", plain("hello", &Selection::single(0, 1)));
    assert_eq!("#[|hell]#o", plain("hello", &Selection::single(4, 0)));
    assert_eq!("#[hell|]#o", plain("hello", &Selection::single(0, 4)));
    assert_eq!("#[|hello]#", plain("hello", &Selection::single(5, 0)));
    assert_eq!("#[hello|]#", plain("hello", &Selection::single(0, 5)));
}

#[test]
fn plain_multi() {
    assert_eq!(
        plain(
            "hello",
            &Selection::new(SmallVec::from_slice(&[Range::new(1, 0), Range::new(5, 4)]), 0)
        ),
        String::from("#[|h]#ell#(|o)#")
    );
    assert_eq!(
        plain(
            "hello",
            &Selection::new(SmallVec::from_slice(&[Range::new(0, 1), Range::new(4, 5)]), 0)
        ),
        String::from("#[h|]#ell#(o|)#")
    );
    assert_eq!(
        plain(
            "hello",
            &Selection::new(SmallVec::from_slice(&[Range::new(2, 0), Range::new(5, 3)]), 0)
        ),
        String::from("#[|he]#l#(|lo)#")
    );
    assert_eq!(
        plain(
            "hello\r\nhello\r\nhello\r\n",
            &Selection::new(
                SmallVec::from_slice(&[Range::new(7, 5), Range::new(21, 19), Range::new(14, 12)]),
                0
            )
        ),
        String::from("hello#[|\r\n]#hello#(|\r\n)#hello#(|\r\n)#")
    );
}

#[test]
fn plain_multi_byte_code_point() {
    assert_eq!(plain("„“", &Selection::single(1, 0)), String::from("#[|„]#“"));
    assert_eq!(plain("„“", &Selection::single(2, 1)), String::from("„#[|“]#"));
    assert_eq!(plain("„“", &Selection::single(0, 1)), String::from("#[„|]#“"));
    assert_eq!(plain("„“", &Selection::single(1, 2)), String::from("„#[“|]#"));
    assert_eq!(
        plain("they said „hello“", &Selection::single(11, 10)),
        String::from("they said #[|„]#hello“")
    );
}

#[test]
fn plain_multi_code_point_grapheme() {
    assert_eq!(
        plain("hello 👨‍👩‍👧‍👦 goodbye", &Selection::single(13, 6)),
        String::from("hello #[|👨‍👩‍👧‍👦]# goodbye")
    );
}
